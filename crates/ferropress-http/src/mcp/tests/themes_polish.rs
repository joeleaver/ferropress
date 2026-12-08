//! Theme editing over MCP, held to the admin's rules: the built-in theme's files read as
//! the admin reads them, and a write leaving a conflict's markers in the file it settles is
//! refused as the admin's merge editor refuses to save it.

use ferropress_render_form::DEFAULT_THEME;

use super::themes_refusals::refusal;
use super::*;
use crate::admin::tests::themes_api::{Site, THEME};

#[tokio::test]
async fn the_built_ins_files_list_and_read_over_mcp() {
    let dir = tempfile::tempdir().unwrap();
    let site = Site::boot(dir.path()).await;
    let state = &site.state;
    let admin = token_for(&site.store, "ada", "administrator").await;

    let listed = ok(
        state,
        &admin,
        "list_theme_files",
        json!({"theme": DEFAULT_THEME}),
    )
    .await;
    let paths: Vec<&str> = listed["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["path"].as_str().unwrap())
        .collect();
    assert!(
        paths.contains(&"theme.toml") && paths.contains(&"base.html"),
        "{listed}"
    );
    let base = ok(
        state,
        &admin,
        "read_theme_file",
        json!({"theme": DEFAULT_THEME, "path": "base.html"}),
    )
    .await;
    assert!(
        base["content"]
            .as_str()
            .is_some_and(|c| c.contains("<html")),
        "{base}"
    );

    // It has no draft or revisions to read: only its live files, and it is forked to edit.
    let draft = refusal(
        state,
        &admin,
        "read_theme_file",
        json!({"theme": DEFAULT_THEME, "path": "base.html", "from": "draft"}),
    )
    .await;
    assert_eq!(draft["error"], "not_found", "{draft}");
    assert!(
        draft["message"].as_str().unwrap().contains("fork it"),
        "{draft}"
    );
}

#[tokio::test]
async fn a_write_leaving_a_conflicts_markers_is_refused_over_mcp() {
    let dir = tempfile::tempdir().unwrap();
    let site = Site::boot(dir.path()).await;
    let (state, t) = (&site.state, THEME);
    let admin = token_for(&site.store, "ada", "administrator").await;

    // A live edit of the title line, then a deploy changing the same line: a conflict.
    let ours = site.base_with_title("<title>ours</title>").await;
    let v = site.write_base(0, &ours).await;
    assert_eq!(site.publish(v, "ours").await.0, StatusCode::OK);
    site.write_folder_file(
        "base.html",
        &ours.replace("<title>ours</title>", "<title>theirs</title>"),
    );
    site.check_folders().await;
    let rebased = ok(state, &admin, "rebase_theme", json!({"theme": t})).await;
    let version = rebased["draft_version"].as_u64().unwrap();
    let sides = ok(state, &admin, "get_theme_conflicts", json!({"theme": t})).await;
    let proposal = sides["files"][0]["merged"]["content"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(proposal.contains("<<<<<<< ours\n"), "{sides}");

    // The proposed merge written back as it is, markers and all, is refused at each line.
    let refused = refusal(
        state,
        &admin,
        "write_theme_files",
        json!({"theme": t, "draft_version": version,
               "files": [{"path": "base.html", "content": proposal}]}),
    )
    .await;
    assert_eq!(
        (refused["error"].as_str(), refused["field"].as_str()),
        (Some("invalid_input"), Some("base.html")),
        "{refused}"
    );
    let problems = refused["problems"].as_array().unwrap();
    assert_eq!(problems.len(), 3, "{refused}");
    assert!(
        problems.iter().all(|p| p["check"] == "conflict-markers"),
        "{refused}"
    );

    // The clash settled by hand is written, and resolves the conflict with it.
    let settled = proposal
        .lines()
        .filter(|l| !l.starts_with("<<<<<<<") && !l.starts_with(">>>>>>>"))
        .filter(|l| *l != "=======" && !l.contains("<title>theirs</title>"))
        .collect::<Vec<_>>()
        .join("\n")
        + "\n";
    let written = ok(
        state,
        &admin,
        "write_theme_files",
        json!({"theme": t, "draft_version": version,
               "files": [{"path": "base.html", "content": settled}]}),
    )
    .await;
    // Nothing is left to resolve: the draft publishes.
    ok(
        state,
        &admin,
        "publish_theme",
        json!({"theme": t, "draft_version": written["draft_version"], "message": "merged"}),
    )
    .await;
}
