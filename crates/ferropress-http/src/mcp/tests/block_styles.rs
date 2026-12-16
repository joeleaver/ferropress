//! Theme-declared block styles over MCP, as in the admin: listed, and written and read back
//! as a block's `style` in block-tree JSON.

use super::*;
use crate::admin::tests::block_styles::boot_with_styled;

#[tokio::test]
async fn mcp_lists_block_styles_and_a_block_tree_carries_one() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot_with_styled(dir.path());
    let token = token_for(&store, "ann", "editor").await;

    let listed = ok(&state, &token, "list_block_styles", json!({})).await;
    assert_eq!(
        listed["styles"],
        json!([
            {"name": "card", "label": "Card", "blocks": ["layout", "cell"]},
            {"name": "outline", "label": "Outline", "blocks": ["button"]},
        ])
    );

    let tree = json!({"schema_version": 1, "blocks": [{
        "uid": "b1", "style": "outline",
        "kind": {"type": "button", "label": "Go", "href": "/go"},
    }]});
    let id = ok(
        &state,
        &token,
        "create_post",
        json!({ "title": "Styled", "block_tree": tree }),
    )
    .await["id"]
        .as_u64()
        .unwrap();
    let post = ok(&state, &token, "get_post", json!({ "id": id })).await;
    let blocks = &post["content"]["block_tree"]["blocks"];
    assert_eq!(blocks[0]["style"], "outline", "{post}");
    let omits = post["content"]["markdown_omits"].to_string();
    assert!(omits.contains("style"), "{omits}");
}
