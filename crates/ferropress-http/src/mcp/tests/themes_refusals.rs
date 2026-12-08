//! Theme editing over MCP, the hard cases: a stale draft, a deploy waiting for its rebase
//! (resolved with `resolve_theme_conflicts`), a tree the gate fails (`problems`), bad values
//! (`field`), and an export whose patch `git apply`s onto the theme's files.

use std::path::Path;
use std::process::Command;

use ferropress_serve::themes::stored::folder_hash;

use super::*;
use crate::admin::tests::themes_api::{Site, THEME, TITLE_LINE, copy_dir};

/// Call a tool that must be refused; return its whole error answer.
pub(super) async fn refusal(state: &AppState, token: &str, tool: &str, args: Value) -> Value {
    let (is_error, answer) = call(state, token, tool, args).await;
    assert!(is_error, "{tool} should have been refused: {answer}");
    answer
}

/// Write `base.html` with its title line replaced by `title` into the draft at `version`,
/// over MCP: `(is_error, answer)`.
async fn write_title(site: &Site, token: &str, version: u64, title: &str) -> (bool, Value) {
    let content = site.base_with_title(title).await;
    call(
        &site.state,
        token,
        "write_theme_files",
        json!({"theme": THEME, "draft_version": version,
               "files": [{"path": "base.html", "content": content}]}),
    )
    .await
}

#[tokio::test]
async fn a_stale_draft_version_is_a_conflict() {
    let dir = tempfile::tempdir().unwrap();
    let site = Site::boot(dir.path()).await;
    let (state, t) = (&site.state, THEME);
    let admin = token_for(&site.store, "ada", "administrator").await;
    let (_, one) = write_title(&site, &admin, 0, "<title>one</title>").await;
    let v1 = one["draft_version"].as_u64().unwrap();
    let (_, two) = write_title(&site, &admin, v1, "<title>two</title>").await;
    let v2 = two["draft_version"].as_u64().unwrap();

    // Another agent still holds v1: its write, publish and discard are conflicts.
    let (is_error, stale) = write_title(&site, &admin, v1, "<title>stale</title>").await;
    assert!(is_error, "{stale}");
    assert_eq!(stale["error"], "conflict", "{stale}");
    assert!(stale["message"].as_str().is_some_and(|m| !m.is_empty()));
    for (tool, args) in [
        (
            "publish_theme",
            json!({"theme": t, "draft_version": v1, "message": "stale"}),
        ),
        (
            "discard_theme_draft",
            json!({"theme": t, "draft_version": v1}),
        ),
    ] {
        assert_eq!(
            refused(state, &admin, tool, args).await,
            "conflict",
            "{tool}"
        );
    }
    let published = ok(
        state,
        &admin,
        "publish_theme",
        json!({"theme": t, "draft_version": v2, "message": "current"}),
    )
    .await;
    assert_eq!(published["number"], 2);
}

#[tokio::test]
async fn a_conflicting_deploy_is_rebased_and_resolved_over_mcp() {
    let dir = tempfile::tempdir().unwrap();
    let site = Site::boot(dir.path()).await;
    let (state, t) = (&site.state, THEME);
    let admin = token_for(&site.store, "ada", "administrator").await;

    // A live edit of the title line, then a deploy changing the same line.
    let ours = site.base_with_title("<title>ours</title>").await;
    let v = site.write_base(0, &ours).await;
    assert_eq!(site.publish(v, "ours").await.0, StatusCode::OK);
    site.write_folder_file(
        "base.html",
        &ours.replace("<title>ours</title>", "<title>theirs</title>"),
    );
    site.check_folders().await;

    let rebased = ok(state, &admin, "rebase_theme", json!({"theme": t})).await;
    let conflicts: Vec<&str> = rebased["conflicts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["path"].as_str().unwrap())
        .collect();
    assert_eq!(conflicts, ["base.html"], "{rebased}");
    let version = rebased["draft_version"].as_u64().unwrap();

    // Each version of the conflicted file, to merge by hand.
    let sides = ok(state, &admin, "get_theme_conflicts", json!({"theme": t})).await;
    let file = &sides["files"][0];
    assert_eq!(
        (file["path"].as_str(), file["origin"].as_str()),
        (Some("base.html"), Some("draft")),
        "{sides}"
    );
    assert_eq!(file["ours"]["content"], json!(ours), "{sides}");
    assert!(
        file["theirs"]["content"]
            .as_str()
            .unwrap()
            .contains("<title>theirs</title>"),
        "{sides}"
    );
    assert!(
        file["base"]["content"]
            .as_str()
            .unwrap()
            .contains(TITLE_LINE),
        "{sides}"
    );
    // Open, with a proposed merge that marks the title line both sides changed.
    assert_eq!(file["resolved"], json!(null), "{sides}");
    assert_eq!(file["merged"]["conflicts"], 1, "{sides}");
    assert!(
        file["merged"]["content"]
            .as_str()
            .unwrap()
            .contains("<<<<<<< ours\n"),
        "{sides}"
    );

    // Publishing waits for the conflict (a draft still holding one is invalid input, as
    // the admin route answers it); a keep that is neither side names its field.
    let held = refusal(
        state,
        &admin,
        "publish_theme",
        json!({"theme": t, "draft_version": version}),
    )
    .await;
    assert_eq!(held["error"], "invalid_input", "{held}");
    assert!(
        held["message"]
            .as_str()
            .unwrap()
            .contains("conflicts to resolve"),
        "{held}"
    );
    let bad = refusal(
        state,
        &admin,
        "resolve_theme_conflicts",
        json!({"theme": t, "draft_version": version,
               "resolutions": [{"path": "base.html", "keep": "both"}]}),
    )
    .await;
    assert_eq!(
        (bad["error"].as_str(), bad["field"].as_str()),
        (Some("invalid_input"), Some("keep")),
        "{bad}"
    );

    let resolved = ok(
        state,
        &admin,
        "resolve_theme_conflicts",
        json!({"theme": t, "draft_version": version,
               "resolutions": [{"path": "base.html", "keep": "theirs"}]}),
    )
    .await;
    assert_eq!(resolved["conflicts"], json!([]), "{resolved}");
    // Listed as resolved until the draft publishes, and resolvable again.
    let sides = ok(state, &admin, "get_theme_conflicts", json!({"theme": t})).await;
    assert_eq!(sides["files"][0]["resolved"], "theirs", "{sides}");
    let mut resolved = resolved;
    for keep in ["ours", "theirs"] {
        resolved = ok(
            state,
            &admin,
            "resolve_theme_conflicts",
            json!({"theme": t, "draft_version": resolved["draft_version"],
                   "resolutions": [{"path": "base.html", "keep": keep}]}),
        )
        .await;
        let sides = ok(state, &admin, "get_theme_conflicts", json!({"theme": t})).await;
        assert_eq!(sides["files"][0]["resolved"], keep, "{sides}");
    }
    ok(
        state,
        &admin,
        "publish_theme",
        json!({"theme": t, "draft_version": resolved["draft_version"], "message": "take the deploy"}),
    )
    .await;
    let live = ok(
        state,
        &admin,
        "read_theme_file",
        json!({"theme": t, "path": "base.html"}),
    )
    .await;
    assert!(
        live["content"]
            .as_str()
            .unwrap()
            .contains("<title>theirs</title>")
    );
}

#[tokio::test]
async fn a_tree_that_fails_the_gate_is_refused_with_its_problems() {
    let dir = tempfile::tempdir().unwrap();
    let site = Site::boot(dir.path()).await;
    let (state, t) = (&site.state, THEME);
    let admin = token_for(&site.store, "ada", "administrator").await;
    let broken = site.base_with_title("<title>{% if %}</title>").await;

    let written = ok(
        state,
        &admin,
        "write_theme_files",
        json!({"theme": t, "draft_version": 0, "files": [{"path": "base.html", "content": broken}]}),
    )
    .await;
    assert!(
        written["quick_check"]["errors"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["path"] == "base.html"),
        "{written}"
    );
    let validation = ok(state, &admin, "validate_theme", json!({"theme": t})).await;
    assert_eq!(validation["ok"], false, "{validation}");

    let refused = refusal(
        state,
        &admin,
        "publish_theme",
        json!({"theme": t, "draft_version": written["draft_version"], "message": "broken"}),
    )
    .await;
    assert_eq!(refused["error"], "invalid_input", "{refused}");
    let problems = refused["problems"].as_array().expect("problems");
    assert!(
        problems.iter().any(|p| p["severity"] == "error"
            && p["path"] == "base.html"
            && p["check"].is_string()
            && p["message"].is_string()),
        "{refused}"
    );
    let themes = ok(state, &admin, "list_themes", json!({})).await;
    let head = themes["themes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["id"] == THEME)
        .unwrap()["head"]
        .clone();
    assert_eq!(head, 1, "nothing was published");
}

#[tokio::test]
async fn bad_values_name_their_field_and_unknown_themes_are_not_found() {
    let dir = tempfile::tempdir().unwrap();
    let site = Site::boot(dir.path()).await;
    let (state, t) = (&site.state, THEME);
    let admin = token_for(&site.store, "ada", "administrator").await;
    for (tool, args, field) in [
        (
            "list_theme_files",
            json!({"theme": t, "from": "head"}),
            "from",
        ),
        (
            "diff_theme",
            json!({"theme": t, "from": "0", "to": "live"}),
            "from",
        ),
        (
            "export_theme_changes",
            json!({"theme": t, "from": "base"}),
            "from",
        ),
        (
            "list_theme_revisions",
            json!({"theme": t, "limit": 0}),
            "limit",
        ),
        (
            "revert_theme",
            json!({"theme": t, "to": 1, "mode": "loose"}),
            "mode",
        ),
    ] {
        let answer = refusal(state, &admin, tool, args).await;
        assert_eq!(
            (answer["error"].as_str(), answer["field"].as_str()),
            (Some("invalid_input"), Some(field)),
            "{tool}: {answer}"
        );
    }
    for (tool, args) in [
        ("list_theme_revisions", json!({"theme": "nope"})),
        ("get_theme_revision", json!({"theme": t, "revision": 99})),
        ("export_theme_changes", json!({"theme": t, "from": "draft"})),
    ] {
        assert_eq!(
            refused(state, &admin, tool, args).await,
            "not_found",
            "{tool}"
        );
    }
}

#[tokio::test]
async fn an_exported_patch_git_applies_onto_the_themes_files() {
    let dir = tempfile::tempdir().unwrap();
    let site = Site::boot(dir.path()).await;
    let (state, t) = (&site.state, THEME);
    let admin = token_for(&site.store, "ada", "administrator").await;
    let edited = site.base_with_title("<title>exported</title>").await;

    // Modify one file, add one and delete one, then export the draft.
    ok(
        state,
        &admin,
        "write_theme_files",
        json!({"theme": t, "draft_version": 0, "files": [
            {"path": "base.html", "content": edited},
            {"path": "assets/css/extra.css", "content": "a { color: red; }\n"},
            {"path": "page-wide.html", "delete": true},
        ]}),
    )
    .await;
    let export = ok(
        state,
        &admin,
        "export_theme_changes",
        json!({"theme": t, "from": "draft"}),
    )
    .await;
    let statuses: Vec<(&str, &str)> = export["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| (f["path"].as_str().unwrap(), f["status"].as_str().unwrap()))
        .collect();
    assert_eq!(
        statuses,
        [
            ("assets/css/extra.css", "added"),
            ("base.html", "modified"),
            ("page-wide.html", "deleted"),
        ],
        "{export}"
    );
    let deleted = &export["files"][2];
    assert!(deleted["content"].is_null() && deleted["encoding"].is_null());

    // A copy of the theme's folder (the base) has the export's base hash; the patch applies
    // to it with git, and the result has the exported tree's hash.
    let scratch = tempfile::tempdir().unwrap();
    let folder = scratch.path().join(THEME);
    copy_dir(&site.themes_dir.join(THEME), &folder);
    assert_eq!(
        folder_hash(&folder).unwrap(),
        export["base_hash"].as_str().unwrap()
    );
    let patch_file = scratch.path().join("export.patch");
    std::fs::write(&patch_file, export["patch"].as_str().unwrap()).unwrap();
    git_apply(&folder, &patch_file);
    assert_eq!(
        folder_hash(&folder).unwrap(),
        export["tree_hash"].as_str().unwrap()
    );
    assert_eq!(
        std::fs::read_to_string(folder.join("base.html")).unwrap(),
        edited
    );
    assert!(!folder.join("page-wide.html").exists());
}

/// `git apply` the patch at `patch` inside `folder` (outside any repository, git applies it
/// as `patch` would), failing the test with git's own message if it refuses.
fn git_apply(folder: &Path, patch: &Path) {
    let out = Command::new("git")
        .arg("apply")
        .arg(patch)
        .current_dir(folder)
        // Never let an enclosing repository or the environment redirect git.
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env("GIT_CEILING_DIRECTORIES", folder.parent().unwrap())
        .output()
        .expect("run git");
    assert!(
        out.status.success(),
        "git apply refused the export: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[tokio::test]
async fn a_misspelt_argument_is_refused_not_defaulted() {
    let dir = tempfile::tempdir().unwrap();
    let site = Site::boot(dir.path()).await;
    let admin = token_for(&site.store, "ada", "administrator").await;
    // `form` for `from` would otherwise validate the default state (the draft) silently.
    let (status, body) = rpc(
        &site.state,
        Some(&admin),
        "tools/call",
        json!({ "name": "validate_theme", "arguments": { "theme": THEME, "form": "live" } }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["result"]["isError"], true, "{body}");
    let text = body["result"]["content"][0]["text"]
        .as_str()
        .unwrap_or_default();
    assert!(text.contains("unknown field `form`"), "{text}");
}
