//! The button block: its wire shape, what a save checks, and its reading text.

use super::*;

fn block(kind: BlockKind) -> Block {
    Block {
        uid: "b".to_owned(),
        kind,
        children: Vec::new(),
        style: None,
    }
}

fn check(kind: BlockKind) -> Result<(), String> {
    BlockTree::from_blocks(vec![block(kind)])
        .validate()
        .map_err(|e| e.to_string())
}

fn with(f: impl FnOnce(&mut String, &mut String, &mut Option<String>)) -> BlockKind {
    let mut kind = BlockKind::button("Get in touch", "/contact");
    if let BlockKind::Button {
        label, href, align, ..
    } = &mut kind
    {
        f(label, href, align);
    }
    kind
}

#[test]
fn a_plain_button_writes_only_its_label_and_link() {
    let json = serde_json::to_value(BlockKind::button("Go", "/x")).unwrap();
    assert_eq!(
        json,
        serde_json::json!({"type": "button", "label": "Go", "href": "/x"})
    );
    let full: BlockKind = serde_json::from_value(serde_json::json!({
        "type": "button", "label": "Go", "href": "https://example.com/",
        "align": "center", "new_window": true
    }))
    .unwrap();
    assert_eq!(
        full,
        BlockKind::Button {
            label: "Go".into(),
            href: "https://example.com/".into(),
            align: Some("center".into()),
            new_window: true,
        }
    );
}

#[test]
fn a_save_takes_every_alignment_and_safe_link() {
    for align in BUTTON_ALIGNMENTS {
        check(with(|_, _, a| *a = Some(align.to_owned()))).unwrap();
    }
    for href in [
        "https://example.com/",
        "http://x.test",
        "mailto:a@b.test",
        "/about",
        "#top",
        "page",
    ] {
        check(with(|_, h, _| *h = href.to_owned())).unwrap_or_else(|e| panic!("{href}: {e}"));
    }
}

#[test]
fn a_save_refuses_a_blank_label_an_unsafe_link_a_bad_alignment_or_children() {
    let err = check(with(|l, _, _| *l = " \n".to_owned())).unwrap_err();
    assert!(
        err.contains("blocks[0] (button): a button needs a label"),
        "{err}"
    );
    let err = check(with(|_, h, _| h.clear())).unwrap_err();
    assert!(
        err.contains("blocks[0] (button): a button needs a link"),
        "{err}"
    );
    for href in ["javascript:alert(1)", "data:text/html,x", "/a b"] {
        let err = check(with(|_, h, _| *h = href.to_owned())).unwrap_err();
        assert!(err.contains("is not a safe link"), "{href}: {err}");
    }
    let err = check(with(|_, _, a| *a = Some("justify".to_owned()))).unwrap_err();
    assert!(
        err.contains("align \"justify\" is not one of left, center, right"),
        "{err}"
    );
    let mut b = block(BlockKind::button("Go", "/x"));
    b.children.push(Block {
        uid: "c".to_owned(),
        kind: BlockKind::Separator {},
        children: Vec::new(),
        style: None,
    });
    let err = BlockTree::from_blocks(vec![b])
        .validate()
        .unwrap_err()
        .to_string();
    assert!(err.contains("a button holds no children"), "{err}");
}

#[test]
fn a_button_in_a_cell_is_checked_too() {
    let tree = BlockTree::from_blocks(vec![Block {
        uid: "l".into(),
        kind: BlockKind::layout(),
        children: vec![Block {
            uid: "c".into(),
            kind: BlockKind::cell(),
            children: vec![block(with(|_, h, _| *h = "javascript:x".into()))],
            style: None,
        }],
        style: None,
    }]);
    let err = tree.validate().unwrap_err().to_string();
    assert!(
        err.contains("blocks[0].children[0].children[0] (button)"),
        "{err}"
    );
}

#[test]
fn a_buttons_label_is_reading_text() {
    let tree = BlockTree::from_blocks(vec![block(BlockKind::button("Book a call", "/book"))]);
    assert_eq!(tree.plaintext(), "Book a call");
}
