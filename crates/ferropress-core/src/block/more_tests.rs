//! The read-more break: one at most, at the top level, outside a form, its link text
//! plain; and what a listing shows before it.

use super::*;

fn tree(blocks: serde_json::Value) -> BlockTree {
    BlockTree::from_json_value(serde_json::json!({"schema_version": 1, "blocks": blocks}))
        .expect("reads")
}

fn para(uid: &str, text: &str) -> serde_json::Value {
    serde_json::json!({"uid": uid, "kind": {"type": "paragraph", "runs": [{"text": text}]}})
}

fn more(uid: &str) -> serde_json::Value {
    serde_json::json!({"uid": uid, "kind": {"type": "more"}})
}

#[test]
fn a_break_reads_and_writes_as_its_type_alone_unless_it_has_words() {
    let t = tree(serde_json::json!([para("a", "x"), more("b")]));
    t.validate().expect("one break at the top level");
    assert_eq!(t.blocks[1].kind, BlockKind::more());
    let json = t.to_json_value().unwrap().to_string();
    assert!(json.contains(r#""kind":{"type":"more"}"#), "{json}");

    let worded = tree(serde_json::json!([
        {"uid": "b", "kind": {"type": "more", "text": "Keep reading"}}
    ]));
    worded.validate().expect("plain words");
    assert_eq!(worded.more_text(), Some("Keep reading"));
}

#[test]
fn the_lead_is_the_blocks_before_the_break() {
    let t = tree(serde_json::json!([
        para("a", "one"),
        para("b", "two"),
        more("c"),
        para("d", "three")
    ]));
    assert_eq!(t.more_at(), Some(2));
    let lead = t.lead().expect("a break");
    assert_eq!(lead.blocks.len(), 2);
    assert_eq!(lead.blocks[1].uid, "b");
    assert_eq!(t.more_text(), None);
    // The break gives nothing to the search text.
    assert_eq!(t.plaintext(), "one\ntwo\nthree");

    let none = tree(serde_json::json!([para("a", "one")]));
    assert_eq!(none.more_at(), None);
    assert!(none.lead().is_none());

    let first = tree(serde_json::json!([more("a"), para("b", "one")]));
    assert_eq!(first.lead().expect("a break").blocks, Vec::new());
}

#[test]
fn a_second_break_is_refused_naming_both() {
    let t = tree(serde_json::json!([
        para("a", "x"),
        more("b"),
        para("c", "y"),
        more("d")
    ]));
    let err = t.validate().unwrap_err().to_string();
    assert!(err.contains("blocks[3]"), "{err}");
    assert!(err.contains("blocks[1] is already one"), "{err}");
}

#[test]
fn a_break_inside_another_block_is_refused() {
    let in_list = tree(serde_json::json!([{
        "uid": "l", "kind": {"type": "list", "ordered": false},
        "children": [para("a", "x"), more("b")]
    }]));
    let err = in_list.validate().unwrap_err().to_string();
    assert!(err.contains("blocks[0].children[1]"), "{err}");
    assert!(err.contains("top level"), "{err}");

    let in_cell = tree(serde_json::json!([{
        "uid": "l", "kind": {"type": "layout"},
        "children": [{"uid": "c", "kind": {"type": "cell"}, "children": [more("b")]}]
    }]));
    let err = in_cell.validate().unwrap_err().to_string();
    assert!(err.contains("blocks[0].children[0].children[0]"), "{err}");
}

#[test]
fn a_break_holds_nothing_and_a_form_holds_no_break() {
    let holding = tree(serde_json::json!([{
        "uid": "b", "kind": {"type": "more"}, "children": [para("a", "x")]
    }]));
    let err = holding.validate().unwrap_err().to_string();
    assert!(err.contains("holds no children"), "{err}");

    let form = tree(serde_json::json!([
        more("b"),
        {"uid": "s", "kind": {"type": "form_submit", "label": "Send"}}
    ]));
    let err = form.validate_form_body().unwrap_err().to_string();
    assert!(
        err.contains("form's body holds no read-more break"),
        "{err}"
    );
}

#[test]
fn link_text_is_plain_and_on_one_line() {
    for good in ["Keep reading", "Read the rest \u{2192}", "a"] {
        assert!(is_more_text(good), "{good:?}");
    }
    let long = "x".repeat(MORE_TEXT_MAX + 1);
    for bad in ["", " x", "x ", "two\nlines", "a --> b", long.as_str()] {
        assert!(!is_more_text(bad), "{bad:?}");
        let t = tree(serde_json::json!([
            {"uid": "b", "kind": {"type": "more", "text": bad}}
        ]));
        let err = t.validate().unwrap_err().to_string();
        assert!(err.contains("plain text on one line"), "{bad:?}: {err}");
    }
    assert!(is_more_text(&"x".repeat(MORE_TEXT_MAX)));
}

#[test]
fn a_break_takes_no_style() {
    let t = tree(serde_json::json!([
        {"uid": "b", "kind": {"type": "more"}, "style": "card"}
    ]));
    assert!(t.validate().is_err());
}
