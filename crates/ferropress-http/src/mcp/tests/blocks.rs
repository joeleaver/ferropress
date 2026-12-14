//! The 0.6.0 blocks through MCP: an agent writes a figure (caption, alignment, link,
//! width), a gallery, a separator and a line break as block-tree JSON, reads them back
//! unchanged, and the public page renders them; a tree that breaks a block's rules is
//! refused, and Markdown's `---` is a separator.

use ferropress_core::block::BlockTree;

use super::*;

const TINY_PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAAC0lEQVR42mNk+P+/HgAFhAJ/wlseKgAAAABJRU5ErkJggg==";

/// Upload a one-pixel image; return the `media` value an image block stores for it
/// and the URL the public page serves it at.
pub(super) async fn uploaded(state: &AppState, token: &str) -> (String, String) {
    let url = ok(
        state,
        token,
        "upload_media",
        json!({ "filename": "dot.png", "data_base64": TINY_PNG, "alt": "a dot" }),
    )
    .await["url"]
        .as_str()
        .unwrap()
        .to_owned();
    // The block's own `media` value, as the Markdown path stores it.
    let id = ok(
        state,
        token,
        "create_post",
        json!({ "title": "Probe", "markdown": format!("![a dot]({url})") }),
    )
    .await["id"]
        .clone();
    let post = ok(state, token, "get_post", json!({ "id": id })).await;
    let media = post["content"]["block_tree"]["blocks"][0]["kind"]["media"]
        .as_str()
        .unwrap()
        .to_owned();
    (media, url)
}

fn image(uid: &str, media: &str, extra: Value) -> Value {
    let mut kind = json!({ "type": "image", "media": media, "alt": "a dot" });
    kind.as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    json!({ "uid": uid, "kind": kind })
}

#[tokio::test]
async fn figures_galleries_separators_and_line_breaks_round_trip_and_render() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot(dir.path());
    let token = token_for(&store, "ann", "author").await;
    let (media, url) = uploaded(&state, &token).await;

    let figure = image(
        "01J00000000000000000000FIG",
        &media,
        json!({
            "caption": [{ "text": "Our " }, { "text": "dot", "marks": ["bold"] }],
            "align": "wide",
            "href": "https://example.com/dot",
            "width": 640
        }),
    );
    let mut gallery = json!({
        "uid": "01J00000000000000000000GAL",
        "kind": { "type": "gallery", "columns": 2 },
    });
    gallery["children"] = json!([
        image("01J0000000000000000000GAL1", &media, json!({})),
        image(
            "01J0000000000000000000GAL2",
            &media,
            json!({ "caption": [{ "text": "two" }] })
        ),
    ]);
    let tree = json!({
        "schema_version": 1,
        "blocks": [
            figure,
            { "uid": "01J00000000000000000000SEP", "kind": { "type": "separator" } },
            gallery,
            { "uid": "01J00000000000000000000PAR", "kind": { "type": "paragraph",
              "runs": [{ "text": "line one\nline <two>" }] } },
        ],
    });
    let id = ok(
        &state,
        &token,
        "create_post",
        json!({ "title": "Figures", "block_tree": tree, "status": "published" }),
    )
    .await["id"]
        .clone();

    let post = ok(&state, &token, "get_post", json!({ "id": id })).await;
    let back = BlockTree::from_json_value(post["content"]["block_tree"].clone()).unwrap();
    assert_eq!(
        back,
        BlockTree::from_json_value(tree).unwrap(),
        "stored exactly as given"
    );
    let omits = post["content"]["markdown_omits"].to_string();
    for what in ["caption", "alignment", "link", "width", "gallery"] {
        assert!(omits.contains(what), "{what} not named in {omits}");
    }

    let (status, html) = public_get(&state, "/figures").await;
    assert_eq!(status, StatusCode::OK);
    for want in [
        "<figure class=\"fp-image fp-align-wide\"><a href=\"https://example.com/dot\">",
        "width=\"640\"",
        "<figcaption>Our <strong>dot</strong></figcaption></figure>",
        "<hr>",
        "<figure class=\"fp-gallery\" data-columns=\"2\"><figure class=\"fp-image\">",
        "<figcaption>two</figcaption></figure></figure>",
        "<p>line one<br>line &lt;two&gt;</p>",
    ] {
        assert!(html.contains(want), "{want} missing from {html}");
    }
    // Every image got its URL from the serve layer, the linked one included.
    assert_eq!(html.matches(url.as_str()).count(), 3, "{html}");
}

/// Block trees that break a block's rules: one per rule.
fn bad_trees(media: &str) -> Vec<Value> {
    let para = |uid: &str| json!({ "uid": uid, "kind": { "type": "paragraph", "runs": [{ "text": "hi" }] } });
    let gallery = |children: Vec<Value>| {
        json!({ "uid": "01J00000000000000000000GAL", "kind": { "type": "gallery" },
            "children": children })
    };
    let img = |uid: &str| image(uid, media, json!({}));
    let mut with_child = img("01J00000000000000000000IMG");
    with_child["children"] = json!([para("01J00000000000000000000PAR")]);
    let blocks = [
        vec![image(
            "01J00000000000000000000IMG",
            media,
            json!({ "align": "sideways" }),
        )],
        vec![image(
            "01J00000000000000000000IMG",
            media,
            json!({ "href": "javascript:alert(1)" }),
        )],
        vec![image(
            "01J00000000000000000000IMG",
            media,
            json!({ "width": 0 }),
        )],
        vec![json!({ "uid": "01J00000000000000000000GAL",
            "kind": { "type": "gallery", "columns": 9 },
            "children": [img("01J00000000000000000000IMG")] })],
        vec![gallery(vec![para("01J00000000000000000000PAR")])],
        // An image's children would be indexed by search but never shown.
        vec![with_child],
        // A gallery with no images.
        vec![gallery(Vec::new())],
        // Two images of a gallery sharing a uid, and two blocks anywhere.
        vec![gallery(vec![
            img("01J00000000000000000000IMG"),
            img("01J00000000000000000000IMG"),
        ])],
        vec![
            para("01J00000000000000000000PAR"),
            img("01J00000000000000000000PAR"),
        ],
    ];
    blocks
        .into_iter()
        .map(|blocks| json!({ "schema_version": 1, "blocks": blocks }))
        .collect()
}

/// Every tool that writes a body refuses a tree that breaks a block's rules, and
/// writes nothing: `create_post`, `update_post`, `create_page`, `update_page`.
#[tokio::test]
async fn a_tree_that_breaks_a_blocks_rules_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot(dir.path());
    let token = token_for(&store, "eve", "editor").await;
    let (media, _) = uploaded(&state, &token).await;
    let post = ok(
        &state,
        &token,
        "create_post",
        json!({ "title": "Kept", "markdown": "Kept." }),
    )
    .await["id"]
        .clone();
    let page = ok(
        &state,
        &token,
        "create_page",
        json!({ "title": "Kept page", "markdown": "Kept." }),
    )
    .await["id"]
        .clone();
    let posts_before = ok(&state, &token, "list_posts", json!({})).await;
    let pages_before = ok(&state, &token, "list_pages", json!({})).await;

    for tree in bad_trees(&media) {
        for (tool, args) in [
            ("create_post", json!({ "title": "Bad", "block_tree": tree })),
            ("update_post", json!({ "id": post, "block_tree": tree })),
            ("create_page", json!({ "title": "Bad", "block_tree": tree })),
            ("update_page", json!({ "id": page, "block_tree": tree })),
        ] {
            let (is_error, answer) = call(&state, &token, tool, args).await;
            assert!(
                is_error,
                "{tool}: {tree} should have been refused: {answer}"
            );
            assert!(
                answer.to_string().contains("invalid block tree"),
                "{tool}: {tree}: {answer}"
            );
        }
    }

    // Nothing was written: no new entries, and the bodies are as they were.
    assert_eq!(
        ok(&state, &token, "list_posts", json!({})).await,
        posts_before
    );
    assert_eq!(
        ok(&state, &token, "list_pages", json!({})).await,
        pages_before
    );
    let read = ok(&state, &token, "get_post", json!({ "id": post })).await;
    assert_eq!(read["content"]["markdown"], "Kept.", "{read}");
    let read = ok(&state, &token, "get_page", json!({ "id": page })).await;
    assert_eq!(read["content"]["markdown"], "Kept.", "{read}");
}

#[tokio::test]
async fn markdown_rules_are_separators() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot(dir.path());
    let token = token_for(&store, "ann", "author").await;
    let id = ok(
        &state,
        &token,
        "create_post",
        json!({ "title": "Ruled", "markdown": "a\n\n---\n\nb", "status": "published" }),
    )
    .await["id"]
        .clone();
    let post = ok(&state, &token, "get_post", json!({ "id": id })).await;
    assert_eq!(
        post["content"]["block_tree"]["blocks"][1]["kind"]["type"],
        "separator"
    );
    assert_eq!(post["content"]["markdown"], "a\n\n---\n\nb");
    let (_, html) = public_get(&state, "/ruled").await;
    assert!(html.contains("<p>a</p><hr><p>b</p>"), "{html}");
}
