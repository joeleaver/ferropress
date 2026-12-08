//! `delete_theme`, `restore_theme` and `list_deleted_themes` over MCP: the same service as
//! the admin routes (`admin::tests::themes_api_delete`), reached with a token.

use super::themes_refusals::refusal;
use super::*;
use crate::admin::tests::themes_api::{Site, THEME};
use ferropress_render_form::DEFAULT_THEME;

#[tokio::test]
async fn an_agent_deletes_a_fork_lists_it_and_restores_it() {
    let dir = tempfile::tempdir().unwrap();
    let site = Site::boot(dir.path()).await;
    let state = &site.state;
    let admin = token_for(&site.store, "ada", "administrator").await;
    ok(
        state,
        &admin,
        "fork_theme",
        json!({"theme": DEFAULT_THEME, "new_id": "press", "name": "Press"}),
    )
    .await;

    assert_eq!(
        ok(state, &admin, "delete_theme", json!({"theme": "press"})).await,
        json!({})
    );
    let listed = ok(state, &admin, "list_themes", json!({})).await;
    assert!(
        !listed["themes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["id"] == "press"),
        "{listed}"
    );
    let gone = ok(state, &admin, "list_deleted_themes", json!({})).await;
    let entry = &gone["themes"][0];
    assert_eq!(entry["id"], "press", "{gone}");
    assert_eq!(entry["name"], "Press", "{gone}");
    assert_eq!(entry["deleted_by"], "User ada", "{gone}");
    assert_eq!(
        entry["via_token"]["hint"]
            .as_str()
            .map(|h| h.starts_with("fpat_")),
        Some(true),
        "the token used is named: {gone}"
    );
    assert_eq!(entry["forked_from"], DEFAULT_THEME, "{gone}");
    // Its history stays readable, marked deleted.
    let timeline = ok(
        state,
        &admin,
        "list_theme_revisions",
        json!({"theme": "press"}),
    )
    .await;
    assert_eq!(
        timeline["theme"]["deleted_at"], entry["deleted_at"],
        "{timeline}"
    );
    assert_eq!(timeline["revisions"][0]["number"], 1, "{timeline}");

    // Deleted once; the built-in, a file theme and an unknown id are refused.
    for (theme, kind) in [
        ("press", "invalid_input"),
        (DEFAULT_THEME, "invalid_input"),
        (THEME, "invalid_input"),
        ("nobody", "not_found"),
    ] {
        let detail = refusal(state, &admin, "delete_theme", json!({"theme": theme})).await;
        assert_eq!(detail["error"], kind, "{theme}: {detail}");
    }

    assert_eq!(
        ok(state, &admin, "restore_theme", json!({"theme": "press"})).await,
        json!({})
    );
    let gone = ok(state, &admin, "list_deleted_themes", json!({})).await;
    assert_eq!(gone, json!({"themes": []}));
    let detail = refusal(state, &admin, "restore_theme", json!({"theme": "press"})).await;
    assert_eq!(detail["error"], "invalid_input", "{detail}");
}

/// Write `press`'s `base.html` into its draft at `version`; answers the new version.
async fn write_press(state: &AppState, token: &str, version: u64, content: &str) -> u64 {
    let written = ok(
        state,
        token,
        "write_theme_files",
        json!({"theme": "press", "draft_version": version,
               "files": [{"path": "base.html", "content": content}]}),
    )
    .await;
    written["draft_version"].as_u64().unwrap()
}

/// `press`'s `base.html` as of `from` (`live`, `draft`, …).
async fn press_base(state: &AppState, token: &str, from: &str) -> String {
    let file = ok(
        state,
        token,
        "read_theme_file",
        json!({"theme": "press", "path": "base.html", "from": from}),
    )
    .await;
    file["content"].as_str().unwrap().to_owned()
}

/// A deleted theme takes no write from an agent until it is restored: a draft save, a
/// publish, a revert and a fork of it are each refused as not found, naming the delete, and
/// none of them changes its history, its draft or the theme list.
#[tokio::test]
async fn an_agent_cannot_write_to_a_deleted_theme() {
    let dir = tempfile::tempdir().unwrap();
    let site = Site::boot(dir.path()).await;
    let state = &site.state;
    let admin = token_for(&site.store, "ada", "administrator").await;
    ok(
        state,
        &admin,
        "fork_theme",
        json!({"theme": DEFAULT_THEME, "new_id": "press", "name": "Press"}),
    )
    .await;
    // r2, so there is a revision to revert to; then an open draft to save and publish.
    let live = press_base(state, &admin, "live").await;
    let version = write_press(state, &admin, 0, &format!("{live}<!-- r2 -->\n")).await;
    ok(
        state,
        &admin,
        "publish_theme",
        json!({"theme": "press", "draft_version": version, "message": "r2"}),
    )
    .await;
    let drafted = format!("{live}<!-- the draft -->\n");
    let version = write_press(state, &admin, 0, &drafted).await;
    ok(state, &admin, "delete_theme", json!({"theme": "press"})).await;

    for (tool, args) in [
        (
            "write_theme_files",
            json!({"theme": "press", "draft_version": version,
                   "files": [{"path": "base.html", "content": "<!-- a save -->"}]}),
        ),
        (
            "publish_theme",
            json!({"theme": "press", "draft_version": version, "message": "r3"}),
        ),
        (
            "revert_theme",
            json!({"theme": "press", "to": 1, "message": "back"}),
        ),
        (
            "fork_theme",
            json!({"theme": "press", "new_id": "press-2", "name": "Press 2"}),
        ),
    ] {
        let detail = refusal(state, &admin, tool, args).await;
        assert_eq!(detail["error"], "not_found", "{tool}: {detail}");
        assert!(
            detail["message"]
                .as_str()
                .is_some_and(|m| m.contains("press is deleted")),
            "{tool} names the delete: {detail}"
        );
    }

    // Nothing changed: r2 is still live and the head, the draft is as it was, no fork.
    let gone = ok(state, &admin, "list_deleted_themes", json!({})).await;
    assert_eq!(
        (
            gone["themes"][0]["live_revision"].as_u64(),
            gone["themes"][0]["head"].as_u64()
        ),
        (Some(2), Some(2)),
        "{gone}"
    );
    assert_eq!(
        press_base(state, &admin, "draft").await,
        drafted,
        "the draft is kept"
    );
    let listed = ok(state, &admin, "list_themes", json!({})).await;
    assert!(
        !listed["themes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["id"] == "press-2"),
        "no fork was made: {listed}"
    );
}
