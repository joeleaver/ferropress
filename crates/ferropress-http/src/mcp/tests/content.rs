//! Content formats: Markdown images are Media, embeds travel as fenced JSON, and a
//! body Markdown can't fully say is flagged on read so an agent edits it through the
//! block tree.

use ferropress_core::block::{Block, BlockKind, BlockTree, InlineRun};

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

    let markdown = format!("Look:\n\n![a dot]({url})");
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
    // Leading spaces: the editor keeps them, Markdown can't.
    let tree = BlockTree::from_blocks(vec![Block {
        uid: "01J0000000000000000000PARA".to_owned(),
        kind: BlockKind::Paragraph {
            runs: vec![InlineRun {
                text: "  indented".to_owned(),
                marks: Vec::new(),
                href: None,
            }],
        },
        children: Vec::new(),
    }])
    .to_json_value()
    .unwrap();

    let id = ok(
        &state,
        &token,
        "create_post",
        json!({ "title": "Indented", "block_tree": tree }),
    )
    .await["id"]
        .as_u64()
        .unwrap();
    let post = ok(&state, &token, "get_post", json!({ "id": id })).await;
    assert_eq!(post["content"]["markdown_complete"], false);
    let omits = post["content"]["markdown_omits"].as_array().unwrap();
    assert_eq!(omits.len(), 1, "{omits:?}");
    assert!(
        omits[0]
            .as_str()
            .unwrap()
            .starts_with("block 1: text Markdown can't keep"),
        "{omits:?}"
    );
    assert_eq!(
        post["content"]["block_tree"], tree,
        "stored exactly as given"
    );
}

#[tokio::test]
async fn an_embed_reads_as_fenced_json_and_writes_back_unchanged() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot(dir.path());
    let token = token_for(&store, "ann", "author").await;
    let embed = BlockKind::Embed {
        provider: "video".to_owned(),
        url: "https://example.test/v/1".to_owned(),
    };
    let tree = BlockTree::from_blocks(vec![Block {
        uid: "01J0000000000000000000EMBD".to_owned(),
        kind: embed.clone(),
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
    assert_eq!(post["content"]["markdown_complete"], true);
    let markdown = post["content"]["markdown"].as_str().unwrap().to_owned();
    assert!(markdown.starts_with("```fp:embed\n"), "{markdown}");

    // An agent edits around it in Markdown; the embed is kept.
    let edited = format!("Watch this:\n\n{markdown}");
    ok(
        &state,
        &token,
        "update_post",
        json!({ "id": id, "markdown": edited }),
    )
    .await;
    let post = ok(&state, &token, "get_post", json!({ "id": id })).await;
    let blocks = BlockTree::from_json_value(post["content"]["block_tree"].clone())
        .unwrap()
        .blocks;
    assert_eq!(blocks.len(), 2);
    assert_eq!(blocks[1].kind, embed);
}
