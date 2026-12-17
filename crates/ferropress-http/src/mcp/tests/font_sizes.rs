//! Theme-declared font sizes over MCP, as in the admin: listed, and written and read back
//! as a paragraph's `font_size` in block-tree JSON.

use super::*;
use crate::admin::tests::block_styles::boot_with_styled;

#[tokio::test]
async fn mcp_lists_font_sizes_and_a_block_tree_carries_one() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot_with_styled(dir.path());
    let token = token_for(&store, "ann", "editor").await;

    let listed = ok(&state, &token, "list_font_sizes", json!({})).await;
    assert_eq!(
        listed["sizes"],
        json!([
            {"name": "medium", "label": "Medium"},
            {"name": "x-large", "label": "Extra large"},
        ])
    );

    let tree = json!({"schema_version": 1, "blocks": [{
        "uid": "p1",
        "kind": {"type": "paragraph", "font_size": "x-large", "runs": [{"text": "Hello"}]},
    }]});
    let id = ok(
        &state,
        &token,
        "create_post",
        json!({ "title": "Sized", "block_tree": tree }),
    )
    .await["id"]
        .as_u64()
        .unwrap();
    let post = ok(&state, &token, "get_post", json!({ "id": id })).await;
    let blocks = &post["content"]["block_tree"]["blocks"];
    assert_eq!(blocks[0]["kind"]["font_size"], "x-large", "{post}");
    let omits = post["content"]["markdown_omits"].to_string();
    assert!(omits.contains("font size `x-large`"), "{omits}");
}
