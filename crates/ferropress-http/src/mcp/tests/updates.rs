//! Partial updates keep everything they aren't given; contradictory or oversized
//! arguments are refused.

use super::*;

/// A valid 1×1 PNG, base64.
const TINY_PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAAC0lEQVR42mNk+P+/HgAFhAJ/wlseKgAAAABJRU5ErkJggg==";

/// `record` without the fields an update is expected to change.
fn unchanged_part(mut record: Value) -> Value {
    let map = record.as_object_mut().unwrap();
    map.remove("title");
    map.remove("updated_at");
    record
}

async fn upload(state: &AppState, token: &str) -> u64 {
    ok(
        state,
        token,
        "upload_media",
        json!({ "filename": "dot.png", "data_base64": TINY_PNG, "alt": "a dot" }),
    )
    .await["id"]
        .as_u64()
        .unwrap()
}

#[tokio::test]
async fn update_post_keeps_terms_featured_image_date_and_body() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot(dir.path());
    seed_taxonomy(&store, "tag", false, true).await;
    let token = token_for(&store, "ann", "editor").await;
    let media = upload(&state, &token).await;
    let id = ok(
        &state,
        &token,
        "create_post",
        json!({
            "title": "Before",
            "markdown": "Body stays.",
            "featured_media": media,
            "publish_date": "2026-01-02T03:04:05",
            "new_terms": [{ "taxonomy": "tag", "name": "Rust" }],
        }),
    )
    .await["id"]
        .as_u64()
        .unwrap();
    let before = ok(&state, &token, "get_post", json!({ "id": id })).await;
    assert_eq!(before["terms"].as_array().unwrap().len(), 1, "{before}");
    assert_eq!(before["featured_media"]["id"], media);
    assert!(!before["publish_date"].is_null(), "{before}");

    ok(
        &state,
        &token,
        "update_post",
        json!({ "id": id, "title": "After" }),
    )
    .await;

    let after = ok(&state, &token, "get_post", json!({ "id": id })).await;
    assert_eq!(after["title"], "After");
    assert_eq!(unchanged_part(after), unchanged_part(before));
}

#[tokio::test]
async fn update_page_keeps_parent_template_order_and_featured_image() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot(dir.path());
    let token = token_for(&store, "ann", "editor").await;
    let media = upload(&state, &token).await;
    let parent = ok(&state, &token, "create_page", json!({ "title": "Parent" })).await["id"]
        .as_u64()
        .unwrap();
    let id = ok(
        &state,
        &token,
        "create_page",
        json!({
            "title": "Before",
            "markdown": "Body stays.",
            "parent": parent,
            "menu_order": 3,
            "template": "page-wide",
            "featured_media": media,
            "publish_date": "2026-01-02T03:04:05",
        }),
    )
    .await["id"]
        .as_u64()
        .unwrap();
    let before = ok(&state, &token, "get_page", json!({ "id": id })).await;
    assert_eq!(before["parent"], parent, "{before}");
    assert_eq!(before["template"], "page-wide");
    assert_eq!(before["menu_order"], 3);

    ok(
        &state,
        &token,
        "update_page",
        json!({ "id": id, "title": "After" }),
    )
    .await;

    let after = ok(&state, &token, "get_page", json!({ "id": id })).await;
    assert_eq!(after["title"], "After");
    assert_eq!(unchanged_part(after), unchanged_part(before));
}

#[tokio::test]
async fn contradictory_arguments_are_refused_by_name() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot(dir.path());
    let token = token_for(&store, "ann", "editor").await;
    let media = upload(&state, &token).await;
    let post = ok(&state, &token, "create_post", json!({ "title": "P" })).await["id"]
        .as_u64()
        .unwrap();
    let page = ok(&state, &token, "create_page", json!({ "title": "Q" })).await["id"]
        .as_u64()
        .unwrap();

    for (tool, id) in [("update_post", post), ("update_page", page)] {
        for (args, field) in [
            (
                json!({ "id": id, "featured_media": media, "clear_featured_media": true }),
                "featured_media",
            ),
            (
                json!({ "id": id, "publish_date": "2026-01-02T03:04:05", "clear_publish_date": true }),
                "publish_date",
            ),
            (
                json!({ "id": id, "markdown": "x", "block_tree": { "schema_version": 1, "blocks": [] } }),
                "markdown",
            ),
        ] {
            let (is_error, answer) = call(&state, &token, tool, args).await;
            assert!(is_error, "{tool}: {answer}");
            assert_eq!(answer["error"], "invalid_input", "{tool}: {answer}");
            assert_eq!(answer["field"], field, "{tool}: {answer}");
        }
    }
    // Nothing was changed by the refused calls.
    let kept = ok(&state, &token, "get_post", json!({ "id": post })).await;
    assert!(kept["featured_media"].is_null(), "{kept}");
}

#[tokio::test]
async fn a_body_bigger_than_the_admin_accepts_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot(dir.path());
    let token = token_for(&store, "ann", "editor").await;
    let huge = "word ".repeat(crate::mcp::content::MAX_BODY_BYTES / 5 + 1);

    let (is_error, answer) = call(
        &state,
        &token,
        "create_post",
        json!({ "title": "Too big", "markdown": huge }),
    )
    .await;
    assert!(is_error, "{answer}");
    assert_eq!(answer["field"], "markdown", "{answer}");
    assert!(
        answer["message"].as_str().unwrap().contains("Markdown is"),
        "refused before parsing: {answer}"
    );

    // Short Markdown can still make a body too big as JSON (each word a paragraph).
    let wide = "w\n\n".repeat(crate::mcp::content::MAX_BODY_BYTES / 6);
    let (is_error, answer) = call(
        &state,
        &token,
        "create_post",
        json!({ "title": "Too big as JSON", "markdown": wide }),
    )
    .await;
    assert!(is_error, "{answer}");
    assert!(
        answer["message"]
            .as_str()
            .unwrap()
            .contains("block-tree JSON"),
        "{answer}"
    );

    // Just under the limit is fine.
    let fits = "word ".repeat(crate::mcp::content::MAX_BODY_BYTES / 10);
    ok(
        &state,
        &token,
        "create_post",
        json!({ "title": "Fits", "markdown": fits }),
    )
    .await;
}
