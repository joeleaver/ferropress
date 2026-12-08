//! The trash and the excerpt over MCP: the same services the admin uses, so the same
//! rules (a trashed entry can't be edited, delete for good only from the trash).

use super::*;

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
