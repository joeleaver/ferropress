//! Theme editing over MCP (`docs/design/theme-editing-surface.md`, section 7.2): who may
//! call the tools, and each tool's happy path, against the bundled example theme checked in
//! as a file theme. Conflicts, the gate and the export's `git apply` are in
//! `themes_refusals`.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;

use super::themes_refusals::refusal;
use super::*;
use crate::admin::tests::themes_api::{Site, THEME, TITLE_LINE};
use crate::admin::tests::themes_api_zip::theme_zip;

/// Every theme-editing tool, with arguments an Administrator's call would accept.
fn every_tool() -> Vec<(&'static str, Value)> {
    let t = THEME;
    vec![
        ("list_themes", json!({})),
        ("list_theme_files", json!({"theme": t})),
        ("read_theme_file", json!({"theme": t, "path": "base.html"})),
        (
            "write_theme_files",
            json!({"theme": t, "draft_version": 0, "files": [{"path": "a.html", "content": "x"}]}),
        ),
        (
            "discard_theme_draft",
            json!({"theme": t, "draft_version": 1}),
        ),
        ("reset_theme_files", json!({"theme": t, "draft_version": 1})),
        (
            "resolve_theme_conflicts",
            json!({"theme": t, "draft_version": 1, "resolutions": []}),
        ),
        ("validate_theme", json!({"theme": t, "from": "live"})),
        ("publish_theme", json!({"theme": t, "draft_version": 1})),
        ("list_theme_revisions", json!({"theme": t})),
        ("get_theme_revision", json!({"theme": t, "revision": 1})),
        (
            "diff_theme",
            json!({"theme": t, "from": "base", "to": "live"}),
        ),
        ("revert_theme", json!({"theme": t, "to": 1})),
        ("rebase_theme", json!({"theme": t})),
        ("get_theme_conflicts", json!({"theme": t})),
        ("export_theme_changes", json!({"theme": t})),
        ("preview_theme", json!({"theme": t, "path": "/"})),
        (
            "fork_theme",
            json!({"theme": t, "new_id": "minimal-copy", "name": "Minimal copy"}),
        ),
        ("get_theme_lineage", json!({"theme": t})),
        ("delete_theme", json!({"theme": t})),
        ("restore_theme", json!({"theme": t})),
        ("list_deleted_themes", json!({})),
        (
            "import_theme",
            json!({"zip_base64": STANDARD.encode(theme_zip("harbor", None))}),
        ),
    ]
}

/// The example theme's entry in a `list_themes` answer.
fn minimal(themes: &Value) -> Value {
    themes["themes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["id"] == THEME)
        .unwrap()
        .clone()
}

#[tokio::test]
async fn an_editors_token_is_refused_every_theme_tool_and_nothing_changes() {
    let dir = tempfile::tempdir().unwrap();
    let site = Site::boot(dir.path()).await;
    let editor = token_for(&site.store, "eddie", "editor").await;
    let admin = token_for(&site.store, "ada", "administrator").await;

    let tools = every_tool();
    // Every tool the server serves for themes is in the list (so a new one can't skip this).
    let served: Vec<String> = crate::mcp::tool_names(site.state.clone())
        .into_iter()
        .filter(|n| n.contains("theme") && !n.ends_with("_theme_settings"))
        .collect();
    for name in &served {
        assert!(
            tools.iter().any(|(t, _)| t == name),
            "{name} is not in every_tool()"
        );
    }
    assert_eq!(served.len(), tools.len(), "{served:?}");

    for (tool, args) in tools {
        assert_eq!(
            refused(&site.state, &editor, tool, args).await,
            "forbidden",
            "{tool}"
        );
    }
    // No draft was started, no revision made.
    let themes = ok(&site.state, &admin, "list_themes", json!({})).await;
    let entry = minimal(&themes);
    assert!(entry["draft"].is_null(), "{entry}");
    assert_eq!(entry["head"], 1, "{entry}");
    assert!(
        themes["themes"]
            .as_array()
            .unwrap()
            .iter()
            .all(|t| t["id"] != "minimal-copy"),
        "the refused fork made a theme: {themes}"
    );
}

#[tokio::test]
async fn an_administrator_edits_validates_publishes_reads_history_and_reverts() {
    let dir = tempfile::tempdir().unwrap();
    let site = Site::boot(dir.path()).await;
    let (state, t) = (&site.state, THEME);
    let admin = token_for(&site.store, "ada", "administrator").await;

    let themes = ok(state, &admin, "list_themes", json!({})).await;
    let entry = minimal(&themes);
    assert_eq!(
        (entry["kind"].as_str(), entry["live_revision"].as_u64()),
        (Some("files"), Some(1)),
        "{entry}"
    );

    let files = ok(state, &admin, "list_theme_files", json!({"theme": t})).await;
    assert!(
        files["files"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["path"] == "base.html" && f["kind"] == "template"),
        "{files}"
    );
    let base = ok(
        state,
        &admin,
        "read_theme_file",
        json!({"theme": t, "path": "base.html"}),
    )
    .await;
    assert_eq!(base["encoding"], "utf8");
    let original = base["content"].as_str().unwrap().to_owned();
    assert!(original.contains(TITLE_LINE));

    // Write, validate, publish: revision 2, made over MCP with this token.
    let edited = original.replace(TITLE_LINE, "<title>{{ page_title }} · by agent</title>");
    let written = ok(
        state,
        &admin,
        "write_theme_files",
        json!({"theme": t, "draft_version": 0, "files": [
            {"path": "base.html", "content": edited},
            {"path": "assets/css/extra.css", "content_base64": "YXtjb2xvcjpyZWR9Cg=="},
        ]}),
    )
    .await;
    assert_eq!(written["quick_check"]["errors"], json!([]), "{written}");
    let version = written["draft_version"].as_u64().unwrap();
    let draft_file = ok(
        state,
        &admin,
        "read_theme_file",
        json!({"theme": t, "path": "assets/css/extra.css", "from": "draft"}),
    )
    .await;
    assert_eq!(draft_file["content"], "a{color:red}\n");

    let validation = ok(state, &admin, "validate_theme", json!({"theme": t})).await;
    assert_eq!(validation["ok"], true, "{validation}");
    assert!(!validation["pages_rendered"].as_array().unwrap().is_empty());

    let published = ok(
        state,
        &admin,
        "publish_theme",
        json!({"theme": t, "draft_version": version, "message": "Agent edit"}),
    )
    .await;
    assert_eq!(published["number"], 2, "{published}");
    assert_eq!(published["source"], "mcp");
    assert_eq!(published["message"], "Agent edit");
    assert_eq!(published["via_token"]["name"], "test", "{published}");
    assert!(published["warnings"].is_array());
    let live = ok(
        state,
        &admin,
        "read_theme_file",
        json!({"theme": t, "path": "base.html"}),
    )
    .await;
    assert!(live["content"].as_str().unwrap().contains("· by agent"));

    // History: the timeline, one revision's files and audit rows, and the diff.
    let page = ok(state, &admin, "list_theme_revisions", json!({"theme": t})).await;
    let numbers: Vec<u64> = page["revisions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["number"].as_u64().unwrap())
        .collect();
    assert_eq!(numbers, [2, 1], "{page}");
    let one = ok(
        state,
        &admin,
        "list_theme_revisions",
        json!({"theme": t, "limit": 1, "source": "mcp"}),
    )
    .await;
    assert_eq!(one["revisions"].as_array().unwrap().len(), 1, "{one}");
    let rev = ok(
        state,
        &admin,
        "get_theme_revision",
        json!({"theme": t, "revision": 2}),
    )
    .await;
    assert!(
        rev["files"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["path"] == "assets/css/extra.css"),
        "{rev}"
    );
    assert!(
        rev["audit"]
            .as_array()
            .unwrap()
            .iter()
            .any(|a| a["action"] == "publish"),
        "{rev}"
    );
    let diff = ok(
        state,
        &admin,
        "diff_theme",
        json!({"theme": t, "from": "base", "to": "live"}),
    )
    .await;
    let patch = diff["files"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["path"] == "base.html")
        .and_then(|f| f["patch"].as_str())
        .unwrap();
    assert!(
        patch.contains("+<title>{{ page_title }} · by agent</title>"),
        "{diff}"
    );

    // Export live: both changed files, with the patch.
    let export = ok(state, &admin, "export_theme_changes", json!({"theme": t})).await;
    assert_eq!(export["from"], "live");
    assert_eq!(export["revision"], 2);
    let paths: Vec<&str> = export["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["path"].as_str().unwrap())
        .collect();
    assert_eq!(paths, ["assets/css/extra.css", "base.html"], "{export}");
    assert!(
        export["patch"]
            .as_str()
            .unwrap()
            .contains("diff --git a/base.html b/base.html")
    );

    // Revert to revision 1: revision 3, the edit gone.
    let reverted = ok(
        state,
        &admin,
        "revert_theme",
        json!({"theme": t, "to": 1, "message": "Undo"}),
    )
    .await;
    assert_eq!(
        (
            reverted["number"].as_u64(),
            reverted["reverted_to"].as_u64()
        ),
        (Some(3), Some(1)),
        "{reverted}"
    );
    let live = ok(
        state,
        &admin,
        "read_theme_file",
        json!({"theme": t, "path": "base.html"}),
    )
    .await;
    assert_eq!(live["content"].as_str().unwrap(), original);
}

#[tokio::test]
async fn a_draft_is_reset_rebased_and_discarded() {
    let dir = tempfile::tempdir().unwrap();
    let site = Site::boot(dir.path()).await;
    let (state, t) = (&site.state, THEME);
    let admin = token_for(&site.store, "ada", "administrator").await;
    let edited = site.base_with_title("<title>x</title>").await;

    let v1 = ok(
        state,
        &admin,
        "write_theme_files",
        json!({"theme": t, "draft_version": 0, "files": [{"path": "base.html", "content": edited}]}),
    )
    .await["draft_version"]
        .as_u64()
        .unwrap();
    let v2 = ok(
        state,
        &admin,
        "reset_theme_files",
        json!({"theme": t, "draft_version": v1, "paths": ["base.html"]}),
    )
    .await["draft_version"]
        .as_u64()
        .unwrap();
    assert!(v2 > v1);
    let diff = ok(
        state,
        &admin,
        "diff_theme",
        json!({"theme": t, "from": "live", "to": "draft"}),
    )
    .await;
    assert_eq!(diff["files"], json!([]), "{diff}");

    // Nothing moved under the draft: the rebase answers it as it is, conflict-free.
    let rebased = ok(state, &admin, "rebase_theme", json!({"theme": t})).await;
    assert_eq!(rebased["conflicts"], json!([]), "{rebased}");
    let v3 = rebased["draft_version"].as_u64().unwrap();

    let discarded = ok(
        state,
        &admin,
        "discard_theme_draft",
        json!({"theme": t, "draft_version": v3}),
    )
    .await;
    assert_eq!(discarded, json!({}));
    let themes = ok(state, &admin, "list_themes", json!({})).await;
    assert!(minimal(&themes)["draft"].is_null());
}

#[tokio::test]
async fn preview_theme_renders_the_draft_live_or_a_revision_with_loadable_assets() {
    let dir = tempfile::tempdir().unwrap();
    let site = Site::boot(dir.path()).await;
    let (state, t) = (&site.state, THEME);
    let admin = token_for(&site.store, "ada", "administrator").await;
    let titled = |text: &str| format!("<title>{text}</title>");

    let draft = site.base_with_title(&titled("Drafted")).await;
    site.write_base(0, &draft).await;
    // The draft by default: rendered on the site's content, problems as data.
    let page = ok(
        state,
        &admin,
        "preview_theme",
        json!({"theme": t, "path": "/"}),
    )
    .await;
    assert_eq!(page["status"], 200, "{page}");
    assert_eq!(page["problems"], json!([]), "{page}");
    let html = page["html"].as_str().unwrap();
    assert!(html.contains(&titled("Drafted")), "{html}");
    // Its asset URLs carry a token, and load without any session.
    let from = html
        .find("/_fp/theme-preview/")
        .expect("asset URLs under the preview");
    let url = &html[from..from + html[from..].find('"').unwrap()];
    let (status, _) = public_get(state, url).await;
    assert_eq!(status, StatusCode::OK, "{url}");

    // Live and revision 1 are the folder's title line; a miss is the theme's 404.
    for from in ["live", "1"] {
        let page = ok(
            state,
            &admin,
            "preview_theme",
            json!({"theme": t, "path": "/", "from": from}),
        )
        .await;
        let html = page["html"].as_str().unwrap();
        assert!(!html.contains("Drafted"), "{from}: {html}");
        assert!(html.contains("<title>"), "{from}: {html}");
    }
    let missing = ok(
        state,
        &admin,
        "preview_theme",
        json!({"theme": t, "path": "/no-such-page"}),
    )
    .await;
    assert_eq!(missing["status"], 404, "{missing}");

    // Refusals: base is no tree, a URL is no path, an unknown revision is not found.
    for (args, field) in [
        (json!({"theme": t, "path": "/", "from": "base"}), "from"),
        (json!({"theme": t, "path": "https://example.test/"}), "path"),
    ] {
        let answer = refusal(state, &admin, "preview_theme", args).await;
        assert_eq!(
            (answer["error"].as_str(), answer["field"].as_str()),
            (Some("invalid_input"), Some(field)),
            "{answer}"
        );
    }
    assert_eq!(
        refused(
            state,
            &admin,
            "preview_theme",
            json!({"theme": t, "path": "/", "from": "9"}),
        )
        .await,
        "not_found"
    );
}
