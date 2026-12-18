//! Theme-declared text colours over MCP, as in the admin: listed, and written and read
//! back as a run's `color`, in block-tree JSON and in Markdown.

use super::*;
use crate::admin::tests::block_styles::boot_with_styled;

#[tokio::test]
async fn mcp_lists_colors_and_a_body_carries_both_forms() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot_with_styled(dir.path());
    let token = token_for(&store, "ann", "editor").await;

    let listed = ok(&state, &token, "list_colors", json!({})).await;
    assert_eq!(
        listed["colors"],
        json!([
            {"name": "accent", "label": "Accent", "swatch": "#1f4e5f"},
            {"name": "rust", "label": "Rust", "swatch": "#a1260d"},
        ])
    );

    let tree = json!({"schema_version": 1, "blocks": [{
        "uid": "p1",
        "kind": {"type": "paragraph", "runs": [
            {"text": "theme", "color": "accent"},
            {"text": " and "},
            {"text": "exact", "color": "#33cccc"},
        ]},
    }]});
    let id = ok(
        &state,
        &token,
        "create_post",
        json!({ "title": "Coloured", "block_tree": tree }),
    )
    .await["id"]
        .as_u64()
        .unwrap();
    let post = ok(&state, &token, "get_post", json!({ "id": id })).await;
    let runs = &post["content"]["block_tree"]["blocks"][0]["kind"]["runs"];
    assert_eq!(runs[0]["color"], "accent", "{post}");
    assert_eq!(runs[2]["color"], "#33cccc", "{post}");
    let markdown = post["content"]["markdown"].as_str().unwrap_or_default();
    assert!(
        markdown.contains("<span style=\"color:accent\">theme</span>"),
        "{markdown}"
    );

    let id = ok(
        &state,
        &token,
        "create_post",
        json!({
            "title": "From Markdown",
            "markdown": "A <span style=\"color:rust\">rust</span> and \
                         <span style=\"color:#a1260d\">exact</span> word\n",
        }),
    )
    .await["id"]
        .as_u64()
        .unwrap();
    let post = ok(&state, &token, "get_post", json!({ "id": id })).await;
    let runs = post["content"]["block_tree"]["blocks"][0]["kind"]["runs"].to_string();
    assert!(runs.contains("\"color\":\"rust\""), "{runs}");
    assert!(runs.contains("\"color\":\"#a1260d\""), "{runs}");
}
