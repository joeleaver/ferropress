//! Layouts through MCP: an agent writes a layout of cells (any blocks in them, an
//! image included) and a spacer as block-tree JSON, reads them back unchanged, and
//! the public page renders them; the Markdown of such a body names what it leaves
//! out; a tree that breaks a layout's rules is refused with the block's path.

use ferropress_core::block::BlockTree;

use super::blocks::uploaded;
use super::*;

fn para(uid: &str, text: &str) -> Value {
    json!({ "uid": uid, "kind": { "type": "paragraph", "runs": [{ "text": text }] } })
}

fn cell(uid: &str, kind: Value, children: Vec<Value>) -> Value {
    let mut kind = kind;
    kind["type"] = json!("cell");
    json!({ "uid": uid, "kind": kind, "children": children })
}

fn layout(uid: &str, kind: Value, cells: Vec<Value>) -> Value {
    let mut kind = kind;
    kind["type"] = json!("layout");
    json!({ "uid": uid, "kind": kind, "children": cells })
}

fn tree(blocks: Vec<Value>) -> Value {
    json!({ "schema_version": 1, "blocks": blocks })
}

#[tokio::test]
async fn layouts_and_spacers_round_trip_and_render() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot(dir.path());
    let token = token_for(&store, "ann", "author").await;
    let (media, url) = uploaded(&state, &token).await;

    let image = json!({ "uid": "01J0000000000000000000IMG1",
        "kind": { "type": "image", "media": media, "alt": "a dot" } });
    let body = tree(vec![
        layout(
            "01J0000000000000000000LAY1",
            json!({ "gap": "2rem", "align": "center", "stack": "medium" }),
            vec![
                cell(
                    "01J0000000000000000000CEL1",
                    json!({ "size": "2fr", "size_narrow": "100%" }),
                    vec![para("01J0000000000000000000PAR1", "Left")],
                ),
                cell(
                    "01J0000000000000000000CEL2",
                    json!({ "size": "33.33%", "align": "end" }),
                    vec![image],
                ),
            ],
        ),
        json!({ "uid": "01J0000000000000000000SPC1",
            "kind": { "type": "spacer", "height": "3rem" } }),
        para("01J0000000000000000000PAR2", "After"),
    ]);
    let id = ok(
        &state,
        &token,
        "create_post",
        json!({ "title": "Columns", "block_tree": body, "status": "published" }),
    )
    .await["id"]
        .clone();

    let post = ok(&state, &token, "get_post", json!({ "id": id })).await;
    let back = BlockTree::from_json_value(post["content"]["block_tree"].clone()).unwrap();
    assert_eq!(
        back,
        BlockTree::from_json_value(body).unwrap(),
        "stored exactly as given"
    );
    // Markdown has no columns or empty space: the cells' blocks in order, and the
    // omissions named.
    assert_eq!(post["content"]["markdown_complete"], false, "{post}");
    let markdown = post["content"]["markdown"].as_str().unwrap();
    assert!(markdown.starts_with("Left\n\n![a dot]("), "{markdown}");
    assert!(markdown.ends_with("After"), "{markdown}");
    let omits = post["content"]["markdown_omits"].to_string();
    for what in ["a layout", "a spacer"] {
        assert!(omits.contains(what), "{what} not named in {omits}");
    }

    let (status, html) = public_get(&state, "/columns").await;
    assert_eq!(status, StatusCode::OK);
    for want in [
        r#"<div class="fp-layout" data-stack="medium" data-align="center" style="--fp-gap:2rem">"#,
        r#"<div class="fp-cell" data-size="2fr" data-size-narrow="100%" style="--fp-cell-flex:2 1 0%;--fp-cell-flex-narrow:"#,
        "<p>Left</p></div>",
        r#"<div class="fp-cell" data-size="33.33%" data-align="end""#,
        r#"<div class="fp-spacer" aria-hidden="true" style="--fp-spacer-height:3rem"></div><p>After</p>"#,
    ] {
        assert!(html.contains(want), "{want} missing from {html}");
    }
    // The image inside a cell got its URL from the serve layer.
    assert!(html.contains(url.as_str()), "{html}");
}

/// Trees that break a layout's rules: each is refused, naming the block's path.
#[tokio::test]
async fn a_tree_that_breaks_a_layouts_rules_is_refused_with_its_path() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot(dir.path());
    let token = token_for(&store, "eve", "editor").await;
    let c = |uid: &str, kind: Value| cell(uid, kind, vec![para(&format!("{uid}P"), "x")]);
    let cases = [
        (
            tree(vec![layout(
                "01J000000000000000000LAY",
                json!({}),
                vec![para("01J000000000000000000PAR", "loose")],
            )]),
            "blocks[0].children[0] (paragraph): a layout holds only cells",
        ),
        (
            tree(vec![c("01J000000000000000000CEL", json!({}))]),
            "blocks[0] (cell): a cell belongs only in a layout",
        ),
        (
            tree(vec![layout(
                "01J000000000000000000LAY",
                json!({}),
                vec![c(
                    "01J000000000000000000CEL",
                    json!({ "size": "calc(50% - 1rem)" }),
                )],
            )]),
            "blocks[0].children[0] (cell): size",
        ),
        (
            tree(vec![layout(
                "01J000000000000000000LAY",
                json!({ "justify": "middle" }),
                vec![c("01J000000000000000000CEL", json!({}))],
            )]),
            "blocks[0] (layout): justify \"middle\" is not one of",
        ),
        (
            tree(vec![layout(
                "01J000000000000000000LAY",
                json!({}),
                Vec::new(),
            )]),
            "blocks[0] (layout): a layout holds 1 to 12 cells, not 0",
        ),
        (
            tree(vec![json!({ "uid": "01J000000000000000000SPC",
                "kind": { "type": "spacer", "height": "1e9px" } })]),
            "blocks[0] (spacer): height",
        ),
    ];
    for (body, want) in cases {
        let (is_error, answer) = call(
            &state,
            &token,
            "create_post",
            json!({ "title": "Bad", "block_tree": body }),
        )
        .await;
        assert!(is_error, "{body} should have been refused: {answer}");
        let answer = answer["message"].as_str().unwrap_or_default().to_owned();
        assert!(answer.starts_with("invalid block tree"), "{answer}");
        assert!(answer.contains(want), "{want} not in {answer}");
    }
    assert_eq!(
        ok(&state, &token, "list_posts", json!({})).await["posts"],
        json!([]),
        "nothing was written"
    );
}
