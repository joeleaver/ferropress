//! Content formats: Markdown images are Media, and a body Markdown can't fully say is
//! flagged on read so an agent edits it through the block tree.

use ferropress_core::block::{Block, BlockKind, BlockTree};

use super::*;

const TINY_PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAAC0lEQVR42mNk+P+/HgAFhAJ/wlseKgAAAABJRU5ErkJggg==";

#[tokio::test]
async fn an_uploaded_image_goes_into_a_body_by_its_url() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot(dir.path());
    let token = token_for(&store, "ann", "author").await;
    let url = ok(
        &state,
        &token,
        "upload_media",
        json!({ "filename": "dot.png", "data_base64": TINY_PNG, "alt": "a dot" }),
    )
    .await["url"]
        .as_str()
        .unwrap()
        .to_owned();

    let markdown = format!("Look:\n\n![a dot]({url})\n");
    let id = ok(
        &state,
        &token,
        "create_post",
        json!({ "title": "Pictured", "markdown": markdown, "status": "published" }),
    )
    .await["id"]
        .as_u64()
        .unwrap();

    let post = ok(&state, &token, "get_post", json!({ "id": id })).await;
    assert_eq!(post["content"]["markdown"], markdown);
    assert_eq!(
        post["content"]["block_tree"]["blocks"][1]["kind"]["type"],
        "image"
    );
    let (status, html) = public_get(&state, "/pictured").await;
    assert_eq!(status, StatusCode::OK);
    assert!(html.contains(&url), "{html}");
}

#[tokio::test]
async fn a_body_markdown_cannot_hold_is_flagged_and_editable_as_a_tree() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot(dir.path());
    let token = token_for(&store, "ann", "author").await;
    let tree = BlockTree::from_blocks(vec![Block {
        uid: "01J0000000000000000000EMBD".to_owned(),
        kind: BlockKind::Embed {
            provider: "video".to_owned(),
            url: "https://example.test/v/1".to_owned(),
        },
        children: Vec::new(),
    }])
    .to_json_value()
    .unwrap();

    let id = ok(
        &state,
        &token,
        "create_post",
        json!({ "title": "Embedded", "block_tree": tree }),
    )
    .await["id"]
        .as_u64()
        .unwrap();
    let post = ok(&state, &token, "get_post", json!({ "id": id })).await;
    assert_eq!(post["content"]["markdown_complete"], false);
    assert!(
        !post["content"]["markdown_omits"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        post["content"]["block_tree"], tree,
        "stored exactly as given"
    );
}
