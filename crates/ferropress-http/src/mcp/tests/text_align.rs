//! Text alignment through MCP: an agent sets a paragraph's and a heading's `align` in
//! block-tree JSON, reads it back unchanged with the Markdown naming what it leaves
//! out, the public page renders it as a class, and an alignment core doesn't allow is
//! refused with its path.

use ferropress_core::block::BlockTree;

use super::*;

fn body() -> Value {
    json!({ "schema_version": 1, "blocks": [
        { "uid": "01J0000000000000000000HED1",
          "kind": { "type": "heading", "level": 2, "align": "center",
                    "runs": [{ "text": "Our rooms" }] } },
        { "uid": "01J0000000000000000000PAR1",
          "kind": { "type": "paragraph", "align": "justify",
                    "runs": [{ "text": "Each one faces the hills." }] } },
        { "uid": "01J0000000000000000000PAR2",
          "kind": { "type": "paragraph", "runs": [{ "text": "Book early." }] } },
    ] })
}

#[tokio::test]
async fn alignment_round_trips_through_mcp_and_renders_as_a_class() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot(dir.path());
    let token = token_for(&store, "ann", "author").await;
    let id = ok(
        &state,
        &token,
        "create_post",
        json!({ "title": "Rooms", "block_tree": body(), "status": "published" }),
    )
    .await["id"]
        .clone();

    let post = ok(&state, &token, "get_post", json!({ "id": id })).await;
    let back = BlockTree::from_json_value(post["content"]["block_tree"].clone()).unwrap();
    assert_eq!(back, BlockTree::from_json_value(body()).unwrap());
    assert_eq!(
        post["content"]["markdown"],
        "## Our rooms\n\nEach one faces the hills.\n\nBook early."
    );
    let omits = post["content"]["markdown_omits"].to_string();
    assert!(omits.contains("the heading alignment `center`"), "{omits}");
    assert!(
        omits.contains("the paragraph alignment `justify`"),
        "{omits}"
    );

    let (status, html) = public_get(&state, "/rooms").await;
    assert_eq!(status, StatusCode::OK);
    for want in [
        r#"<h2 class="fp-text-center">Our rooms</h2>"#,
        r#"<p class="fp-text-justify">Each one faces the hills.</p>"#,
        "<p>Book early.</p>",
    ] {
        assert!(html.contains(want), "{want} missing from {html}");
    }

    // An update takes the heading's alignment off.
    let mut changed = body();
    changed["blocks"][0]["kind"]
        .as_object_mut()
        .unwrap()
        .remove("align");
    ok(
        &state,
        &token,
        "update_post",
        json!({ "id": id, "block_tree": changed.clone() }),
    )
    .await;
    let post = ok(&state, &token, "get_post", json!({ "id": id })).await;
    assert_eq!(
        post["content"]["block_tree"]["blocks"][0],
        changed["blocks"][0]
    );
}

#[tokio::test]
async fn an_alignment_core_does_not_allow_is_refused_with_its_path() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot(dir.path());
    let token = token_for(&store, "eve", "editor").await;
    let mut body = body();
    body["blocks"][1]["kind"]["align"] = json!("start");
    let (is_error, answer) = call(
        &state,
        &token,
        "create_post",
        json!({ "title": "Bad", "block_tree": body }),
    )
    .await;
    assert!(is_error, "should have been refused: {answer}");
    let answer = answer["message"].as_str().unwrap_or_default().to_owned();
    assert!(answer.contains("blocks[1] (paragraph): align"), "{answer}");
}
