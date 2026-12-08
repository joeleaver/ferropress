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
