//! Nav menus: the whole-tree save (`PUT /admin/api/menus/{id}/items`) requires the `rev`
//! the forest was edited from. Without it, or with a stale one, nothing is written, so a
//! save from an editor that loaded the menu earlier can never drop an item added since.

use super::*;

/// Create a menu named `name` and return its id.
async fn create_menu(state: &AppState, cookie: &str, name: &str) -> u64 {
    let (s, body) = send(
        state,
        "POST",
        "/admin/api/menus",
        cookie,
        Some(serde_json::json!({ "name": name })),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "create menu: {body}");
    body["id"].as_u64().unwrap()
}

/// GET a menu's detail.
async fn get_menu(state: &AppState, cookie: &str, menu_id: u64) -> serde_json::Value {
    let (s, body) = send(
        state,
        "GET",
        &format!("/admin/api/menus/{menu_id}"),
        cookie,
        None,
    )
    .await;
    assert_eq!(s, StatusCode::OK, "get menu: {body}");
    body
}

/// The labels of a menu detail's items, in order.
fn labels(detail: &serde_json::Value) -> Vec<String> {
    detail["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["label"].as_str().unwrap().to_owned())
        .collect()
}

#[tokio::test]
async fn a_save_without_rev_is_refused_on_the_rev_field_and_writes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot(dir.path());
    let cookie = admin_cookie(&state, &store).await;
    let menu_id = create_menu(&state, &cookie, "Main").await;

    let (s, body) = send(
        &state,
        "PUT",
        &format!("/admin/api/menus/{menu_id}/items"),
        &cookie,
        Some(serde_json::json!({ "items": [
            { "client_id": "h", "label": "Home", "target": { "kind": "custom", "url": "/" } }
        ]})),
    )
    .await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(body["field"], "rev", "{body}");
    assert!(
        body["error"].as_str().unwrap().contains("rev"),
        "the message names what to send: {body}"
    );

    let after = get_menu(&state, &cookie, menu_id).await;
    assert!(labels(&after).is_empty(), "nothing was written: {after}");
    assert_eq!(after["rev"], 0, "the rev did not move: {after}");
}

#[tokio::test]
async fn a_stale_save_from_another_tab_is_a_conflict_and_keeps_that_tabs_items() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot(dir.path());
    let cookie = admin_cookie(&state, &store).await;
    let menu_id = create_menu(&state, &cookie, "Main").await;

    // Both tabs load the empty menu at rev 0.
    let loaded = get_menu(&state, &cookie, menu_id).await;
    let rev = loaded["rev"].as_i64().unwrap();

    // Tab B saves first.
    let (s, saved) = send(
        &state,
        "PUT",
        &format!("/admin/api/menus/{menu_id}/items"),
        &cookie,
        Some(serde_json::json!({ "rev": rev, "items": [
            { "client_id": "b", "label": "From tab B", "target": { "kind": "custom", "url": "/b" } }
        ]})),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{saved}");
    let new_rev = saved["rev"].as_i64().unwrap();
    assert!(new_rev > rev, "a save moves the rev: {saved}");

    // Tab A saves from its stale load: refused, naming the rev field.
    let (s, body) = send(
        &state,
        "PUT",
        &format!("/admin/api/menus/{menu_id}/items"),
        &cookie,
        Some(serde_json::json!({ "rev": rev, "items": [
            { "client_id": "a", "label": "From tab A", "target": { "kind": "custom", "url": "/a" } }
        ]})),
    )
    .await;
    assert_eq!(s, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["field"], "rev", "{body}");

    let after = get_menu(&state, &cookie, menu_id).await;
    assert_eq!(
        labels(&after),
        ["From tab B"],
        "tab B's save stands: {after}"
    );
    assert_eq!(
        after["rev"], new_rev,
        "the refused save moved nothing: {after}"
    );
}

#[tokio::test]
async fn a_stale_save_cannot_drop_an_auto_added_page() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot(dir.path());
    let cookie = admin_cookie(&state, &store).await;
    let menu_id = create_menu(&state, &cookie, "Main").await;

    // Turn on "automatically add new top-level pages", then load the menu in the editor.
    let (s, body) = send(
        &state,
        "PUT",
        &format!("/admin/api/menus/{menu_id}"),
        &cookie,
        Some(serde_json::json!({ "name": "Main", "auto_add_pages": true })),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{body}");
    let loaded = get_menu(&state, &cookie, menu_id).await;
    let rev = loaded["rev"].as_i64().unwrap();

    // Publishing a top-level page adds it to the menu behind the editor's back.
    let page_id = create_page(&state, &cookie, "contact", None, "published").await;
    let (_, n) = page_items_in_menu(&state, &cookie, menu_id, page_id).await;
    assert_eq!(n, 1, "the page was auto-added");

    // The editor's save from its earlier load would replace the tree with one that
    // lacks the page: refused, and the page item survives.
    let (s, body) = send(
        &state,
        "PUT",
        &format!("/admin/api/menus/{menu_id}/items"),
        &cookie,
        Some(serde_json::json!({ "rev": rev, "items": [
            { "client_id": "h", "label": "Home", "target": { "kind": "custom", "url": "/" } }
        ]})),
    )
    .await;
    assert_eq!(s, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["field"], "rev", "{body}");
    let (_, n) = page_items_in_menu(&state, &cookie, menu_id, page_id).await;
    assert_eq!(n, 1, "the auto-added page is still in the menu");
    let after = get_menu(&state, &cookie, menu_id).await;
    assert!(
        !labels(&after).contains(&"Home".to_owned()),
        "nothing of the refused save was written: {after}"
    );
}

/// The editor saves the items first, then the menu's settings, and keeps the rev the
/// items save answered. That holds only while a settings update leaves the rev alone:
/// if it moved the rev, the editor's next save would be refused as stale.
#[tokio::test]
async fn a_settings_update_does_not_move_the_rev() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot(dir.path());
    let cookie = admin_cookie(&state, &store).await;
    let menu_id = create_menu(&state, &cookie, "Main").await;
    let before = get_menu(&state, &cookie, menu_id).await["rev"].clone();

    let (s, body) = send(
        &state,
        "PUT",
        &format!("/admin/api/menus/{menu_id}"),
        &cookie,
        Some(serde_json::json!({ "name": "Primary", "slug": "primary", "auto_add_pages": true })),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{body}");

    let after = get_menu(&state, &cookie, menu_id).await;
    assert_eq!(after["name"], "Primary", "{after}");
    assert_eq!(
        after["rev"], before,
        "a settings update leaves the rev: {after}"
    );
}
