//! The trash and the excerpt over MCP: the same services the admin uses, so the same
//! rules (a trashed entry can't be edited, delete for good only from the trash).

use super::*;
use crate::admin::tests::{boot_on_disk, shut_down};
use ferropress_core::PAGE_TYPE;
use ferropress_core::value::{ObjectId, TypeName};

fn ids(answer: &Value, key: &str) -> Vec<u64> {
    answer[key]
        .as_array()
        .expect("a list")
        .iter()
        .map(|p| p["id"].as_u64().expect("id"))
        .collect()
}

#[tokio::test]
async fn a_post_is_trashed_listed_restored_and_deleted_for_good() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot(dir.path());
    let token = token_for(&store, "ann", "author").await;
    let id = ok(
        &state,
        &token,
        "create_post",
        json!({ "title": "Gone soon" }),
    )
    .await["id"]
        .as_u64()
        .unwrap();

    assert_eq!(
        refused(
            &state,
            &token,
            "delete_post_permanently",
            json!({ "id": id })
        )
        .await,
        "conflict",
        "only a trashed post can be deleted for good"
    );

    let trashed = ok(&state, &token, "delete_post", json!({ "id": id })).await;
    assert_eq!(trashed["status"], "trashed");
    assert!(trashed["trashed_at"].is_i64());
    assert!(ids(&ok(&state, &token, "list_posts", json!({})).await, "posts").is_empty());
    let trash = ok(&state, &token, "list_trashed_posts", json!({})).await;
    assert_eq!(ids(&trash, "posts"), vec![id]);

    assert_eq!(
        refused(
            &state,
            &token,
            "update_post",
            json!({ "id": id, "title": "x" })
        )
        .await,
        "conflict",
        "a trashed post can't be edited"
    );

    let restored = ok(&state, &token, "restore_post", json!({ "id": id })).await;
    assert_eq!(restored["status"], "draft");
    ok(&state, &token, "delete_post", json!({ "id": id })).await;
    let gone = ok(
        &state,
        &token,
        "delete_post_permanently",
        json!({ "id": id }),
    )
    .await;
    assert_eq!(gone["deleted"], true);
    assert_eq!(
        refused(&state, &token, "get_post", json!({ "id": id })).await,
        "not_found"
    );
}

#[tokio::test]
async fn update_post_cannot_move_a_post_to_the_trash() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot(dir.path());
    let token = token_for(&store, "ann", "author").await;
    let id = ok(&state, &token, "create_post", json!({ "title": "Stay" })).await["id"]
        .as_u64()
        .unwrap();
    let (is_error, answer) = call(
        &state,
        &token,
        "update_post",
        json!({ "id": id, "status": "trashed" }),
    )
    .await;
    assert!(is_error, "{answer}");
    assert_eq!(answer["field"], "status");
}

#[tokio::test]
async fn pages_have_the_same_trash_tools() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot(dir.path());
    let token = token_for(&store, "ed", "editor").await;
    let id = ok(
        &state,
        &token,
        "create_page",
        json!({ "title": "About", "excerpt": "Who we are." }),
    )
    .await["id"]
        .as_u64()
        .unwrap();
    let page = ok(&state, &token, "get_page", json!({ "id": id })).await;
    assert_eq!(page["excerpt"], "Who we are.");
    assert_eq!(page["permalink"], "/about");

    ok(&state, &token, "delete_page", json!({ "id": id })).await;
    let trash = ok(&state, &token, "list_trashed_pages", json!({})).await;
    assert_eq!(ids(&trash, "pages"), vec![id]);
    let restored = ok(&state, &token, "restore_page", json!({ "id": id })).await;
    assert_eq!(restored["status"], "draft");
    ok(&state, &token, "delete_page", json!({ "id": id })).await;
    let gone = ok(
        &state,
        &token,
        "delete_page_permanently",
        json!({ "id": id }),
    )
    .await;
    assert_eq!(gone["deleted"], true);
}

#[tokio::test]
async fn the_excerpt_is_set_kept_and_cleared_over_mcp() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot(dir.path());
    let token = token_for(&store, "ann", "author").await;
    let id = ok(
        &state,
        &token,
        "create_post",
        json!({ "title": "Summary", "excerpt": "In short." }),
    )
    .await["id"]
        .as_u64()
        .unwrap();
    let post = ok(&state, &token, "get_post", json!({ "id": id })).await;
    assert_eq!(post["excerpt"], "In short.");
    assert_eq!(post["permalink"], "/summary");

    ok(
        &state,
        &token,
        "update_post",
        json!({ "id": id, "title": "Summary 2" }),
    )
    .await;
    let post = ok(&state, &token, "get_post", json!({ "id": id })).await;
    assert_eq!(post["excerpt"], "In short.", "leaving it out keeps it");

    ok(
        &state,
        &token,
        "update_post",
        json!({ "id": id, "excerpt": "" }),
    )
    .await;
    let post = ok(&state, &token, "get_post", json!({ "id": id })).await;
    assert_eq!(post["excerpt"], "");
}

/// Scenario: an agent keeps the ids of a post and a page it deleted for good, then writes
/// them back: the post as a menu link (a whole-tree replace), the page as the homepage.
/// After a restart it creates a post and a page. They get new ids, so the menu item and
/// the homepage resolve to nothing, and the old ids stay not found.
#[tokio::test]
async fn ids_an_agent_kept_after_deleting_for_good_never_reach_new_entries() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot_on_disk(dir.path());
    let token = token_for(&store, "ada", "administrator").await;
    // The menu item and the homepage setting exist first, so the stale writes below only
    // change them: the deleted page is still the newest object when the store reopens.
    let menu = ok(&state, &token, "create_menu", json!({ "name": "Main" })).await["id"]
        .as_u64()
        .unwrap();
    ok(
        &state,
        &token,
        "add_menu_item",
        json!({ "menu_id": menu, "label": "Blog", "target": { "kind": "custom", "url": "/blog" } }),
    )
    .await;
    let welcome = ok(&state, &token, "create_page", json!({ "title": "Welcome" })).await["id"]
        .as_u64()
        .unwrap();
    ok(
        &state,
        &token,
        "update_settings",
        json!({ "values": { "reading.show_on_front": "page", "reading.page_on_front": welcome } }),
    )
    .await;
    let news = ok(&state, &token, "create_post", json!({ "title": "News" })).await["id"]
        .as_u64()
        .unwrap();
    let about = ok(&state, &token, "create_page", json!({ "title": "About" })).await["id"]
        .as_u64()
        .unwrap();
    for (trash, purge, id) in [
        ("delete_post", "delete_post_permanently", news),
        ("delete_page", "delete_page_permanently", about),
    ] {
        ok(&state, &token, trash, json!({ "id": id })).await;
        ok(&state, &token, purge, json!({ "id": id })).await;
    }

    let read = ok(&state, &token, "get_menu", json!({ "id": menu })).await;
    let mut item = read["items"][0].clone();
    item["target"] = json!({ "kind": "post", "id": news });
    ok(
        &state,
        &token,
        "replace_menu_items",
        json!({ "id": menu, "rev": read["rev"], "items": [item] }),
    )
    .await;
    ok(
        &state,
        &token,
        "update_settings",
        json!({ "values": { "reading.page_on_front": about } }),
    )
    .await;

    shut_down(store, state).await;
    let (store, state) = boot_on_disk(dir.path());
    let post = ok(
        &state,
        &token,
        "create_post",
        json!({ "title": "Fresh post" }),
    )
    .await["id"]
        .as_u64()
        .unwrap();
    let page = ok(
        &state,
        &token,
        "create_page",
        json!({ "title": "Fresh page" }),
    )
    .await["id"]
        .as_u64()
        .unwrap();
    assert!(
        post != news && post != about && page != news && page != about,
        "deleted ids are never handed out again: {news}, {about} -> {post}, {page}"
    );
    assert_eq!(
        refused(&state, &token, "get_post", json!({ "id": news })).await,
        "not_found"
    );
    assert_eq!(
        refused(&state, &token, "get_page", json!({ "id": about })).await,
        "not_found"
    );
    let menu = ok(&state, &token, "get_menu", json!({ "id": menu })).await;
    let items = menu["items"].as_array().expect("items");
    assert_eq!(items.len(), 1, "{menu}");
    assert_eq!(items[0]["target"]["id"], news, "{menu}");
    let resolved = &items[0]["resolved"];
    assert!(
        resolved["title"].as_str().unwrap().ends_with("(deleted)") && resolved["href"].is_null(),
        "the menu item resolves to nothing: {menu}"
    );
    let settings = ferropress_serve::load_site_settings(&store)
        .await
        .expect("settings");
    assert_eq!(
        settings.front_page_id,
        Some(about),
        "the stale choice is stored"
    );
    assert!(
        store
            .get(&TypeName::from(PAGE_TYPE), ObjectId(about))
            .await
            .is_err(),
        "the homepage choice names no page"
    );
}
