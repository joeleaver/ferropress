//! Buttons through MCP: an agent writes buttons as block-tree JSON (one alone, two side
//! by side in a layout), reads them back unchanged, and the public page renders them;
//! the Markdown of such a body names what it leaves out; an editor's update changes a
//! button; a button that breaks the rules is refused with its path.

use ferropress_core::block::BlockTree;

use super::*;

fn button(uid: &str, kind: Value) -> Value {
    let mut kind = kind;
    kind["type"] = json!("button");
    json!({ "uid": uid, "kind": kind })
}

fn tree(blocks: Vec<Value>) -> Value {
    json!({ "schema_version": 1, "blocks": blocks })
}

fn body() -> Value {
    let cell = |uid: &str, b: Value| json!({ "uid": uid, "kind": { "type": "cell", "size": "auto" }, "children": [b] });
    tree(vec![
        button(
            "01J0000000000000000000BTN1",
            json!({ "label": "Book a call", "href": "/book", "align": "center" }),
        ),
        json!({ "uid": "01J0000000000000000000LAY1",
            "kind": { "type": "layout", "justify": "end", "wrap": true, "stack": "never" },
            "children": [
                cell("01J0000000000000000000CEL1",
                    button("01J0000000000000000000BTN2", json!({ "label": "Mail", "href": "mailto:a@b.test" }))),
                cell("01J0000000000000000000CEL2",
                    button("01J0000000000000000000BTN3",
                        json!({ "label": "Map", "href": "https://maps.example.com/", "new_window": true }))),
            ] }),
    ])
}

#[tokio::test]
async fn buttons_round_trip_through_mcp_and_render() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot(dir.path());
    let token = token_for(&store, "ann", "author").await;
    let id = ok(
        &state,
        &token,
        "create_post",
        json!({ "title": "Contact", "block_tree": body(), "status": "published" }),
    )
    .await["id"]
        .clone();

    let post = ok(&state, &token, "get_post", json!({ "id": id })).await;
    let back = BlockTree::from_json_value(post["content"]["block_tree"].clone()).unwrap();
    assert_eq!(back, BlockTree::from_json_value(body()).unwrap());
    assert_eq!(post["content"]["markdown_complete"], false, "{post}");
    let markdown = post["content"]["markdown"].as_str().unwrap();
    assert!(markdown.starts_with("[Book a call](/book)"), "{markdown}");
    assert!(
        post["content"]["markdown_omits"]
            .to_string()
            .contains("a button"),
        "{post}"
    );

    let (status, html) = public_get(&state, "/contact").await;
    assert_eq!(status, StatusCode::OK);
    for want in [
        r#"<div class="fp-button-wrap fp-button-center"><a class="fp-button" href="/book">Book a call</a></div>"#,
        r#"<a class="fp-button" href="mailto:a@b.test">Mail</a>"#,
        r#"<a class="fp-button" href="https://maps.example.com/" target="_blank" rel="noopener">Map</a>"#,
    ] {
        assert!(html.contains(want), "{want} missing from {html}");
    }

    // An update moves the first button and opens it in a new window.
    let mut changed = body();
    changed["blocks"][0]["kind"]["align"] = json!("right");
    changed["blocks"][0]["kind"]["new_window"] = json!(true);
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
async fn a_button_that_breaks_the_rules_is_refused_with_its_path() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot(dir.path());
    let token = token_for(&store, "eve", "editor").await;
    let cases = [
        (
            json!({ "label": "Go", "href": "javascript:alert(1)" }),
            "blocks[0] (button): href",
        ),
        (
            json!({ "label": "  ", "href": "/x" }),
            "blocks[0] (button): a button needs a label",
        ),
        (
            json!({ "label": "Go", "href": "/x", "align": "justify" }),
            "blocks[0] (button): align",
        ),
    ];
    for (kind, want) in cases {
        let body = tree(vec![button("01J000000000000000000BTN", kind)]);
        let (is_error, answer) = call(
            &state,
            &token,
            "create_post",
            json!({ "title": "Bad", "block_tree": body }),
        )
        .await;
        assert!(is_error, "{body} should have been refused: {answer}");
        let answer = answer["message"].as_str().unwrap_or_default().to_owned();
        assert!(answer.contains(want), "{want} not in {answer}");
    }
}
