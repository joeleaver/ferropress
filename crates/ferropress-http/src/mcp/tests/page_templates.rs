//! Theme-declared page templates over MCP, as in the admin: listed, set on create and
//! update, kept through an edit that doesn't name them, and flagged when the active theme
//! doesn't offer them.

use super::*;
use crate::admin::tests::page_templates::boot_with_paged;

#[tokio::test]
async fn mcp_lists_sets_and_flags_page_templates() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot_with_paged(dir.path());
    let token = token_for(&store, "ann", "editor").await;

    let listed = ok(&state, &token, "list_page_templates", json!({})).await;
    let values: Vec<&str> = listed["templates"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["value"].as_str().unwrap())
        .collect();
    assert_eq!(values, ["", "page-wide", "page-chapter"]);

    let id = ok(
        &state,
        &token,
        "create_page",
        json!({ "title": "Story", "template": "page-chapter" }),
    )
    .await["id"]
        .as_u64()
        .unwrap();
    let page = ok(&state, &token, "get_page", json!({ "id": id })).await;
    assert_eq!(page["template"], "page-chapter");
    assert_eq!(page["template_unavailable"], false);

    state.theme.swap_to(ferropress_render_form::DEFAULT_THEME);
    let page = ok(&state, &token, "get_page", json!({ "id": id })).await;
    assert_eq!(page["template"], "page-chapter", "the value is kept");
    assert_eq!(page["template_unavailable"], true, "{page}");

    // An edit that doesn't name the template keeps it, and the answer flags it.
    let saved = ok(
        &state,
        &token,
        "update_page",
        json!({ "id": id, "title": "Story, edited" }),
    )
    .await;
    assert_eq!(saved["template_unavailable"], true, "{saved}");
    let page = ok(&state, &token, "get_page", json!({ "id": id })).await;
    assert_eq!(page["template"], "page-chapter");

    // A template the theme lacks can't be newly chosen.
    let (is_error, answer) = call(
        &state,
        &token,
        "update_page",
        json!({ "id": id, "template": "page-gallery" }),
    )
    .await;
    assert!(is_error, "{answer}");
    assert!(answer.to_string().contains("page-gallery"), "{answer}");
}
