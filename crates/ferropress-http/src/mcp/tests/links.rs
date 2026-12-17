//! A link that opens a new window through MCP: an agent sets a run's `new_window` in
//! block-tree JSON, reads it back unchanged with the Markdown naming what it leaves out,
//! the public page renders it, and an update without it takes it off.

use ferropress_core::block::BlockTree;

use super::*;

fn body(map: Value) -> Value {
    json!({ "schema_version": 1, "blocks": [
        { "uid": "01J0000000000000000000PAR1",
          "kind": { "type": "paragraph", "runs": [{ "text": "See " }, map, { "text": "." }] } },
    ] })
}

#[tokio::test]
async fn a_links_new_window_round_trips_through_mcp_and_renders() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot(dir.path());
    let token = token_for(&store, "ann", "author").await;
    let map = "https://maps.example.com/";
    let sent = body(json!({ "text": "the map", "href": map, "new_window": true }));
    let id = ok(
        &state,
        &token,
        "create_post",
        json!({ "title": "Walks", "block_tree": sent.clone(), "status": "published" }),
    )
    .await["id"]
        .clone();

    let post = ok(&state, &token, "get_post", json!({ "id": id })).await;
    let back = BlockTree::from_json_value(post["content"]["block_tree"].clone()).unwrap();
    assert_eq!(back, BlockTree::from_json_value(sent).unwrap());
    assert_eq!(
        post["content"]["markdown"],
        "See [the map](https://maps.example.com/)."
    );
    let omits = post["content"]["markdown_omits"].to_string();
    assert!(
        omits.contains("block 1: the new-window setting of a link"),
        "{omits}"
    );

    let (status, html) = public_get(&state, "/walks").await;
    assert_eq!(status, StatusCode::OK);
    let anchor =
        r#"<a href="https://maps.example.com/" target="_blank" rel="noopener">the map</a>"#;
    assert!(html.contains(anchor), "{html}");

    // Left out, the link opens in the same window, and no Markdown is missing.
    ok(
        &state,
        &token,
        "update_post",
        json!({ "id": id, "block_tree": body(json!({ "text": "the map", "href": map })) }),
    )
    .await;
    let post = ok(&state, &token, "get_post", json!({ "id": id })).await;
    let run = &post["content"]["block_tree"]["blocks"][0]["kind"]["runs"][1];
    assert_eq!(run.get("new_window"), None, "{run}");
    assert!(
        post["content"]
            .get("markdown_omits")
            .is_none_or(|o| o.as_array().is_none_or(Vec::is_empty)),
        "{post}"
    );
}
