//! The alignment buttons' transactions, on a document holding every kind of block
//! they meet: headings and paragraphs (aligned or not), a list item, a quote and a
//! code block.

use std::rc::Rc;

use ferropress_core::block::{Block, BlockKind, BlockTree, InlineRun};
use ferropress_editor_bridge::{Figures, block_tree_json_to_node};
use rinch_editor_core::{EditorState, Node, Pos, Schema, Selection, default_plugins};

use super::*;

fn blk(kind: BlockKind, children: Vec<Block>) -> Block {
    Block {
        uid: String::new(),
        kind,
        children,
        style: None,
    }
}

fn runs(text: &str) -> Vec<InlineRun> {
    vec![InlineRun {
        text: text.to_owned(),
        marks: Vec::new(),
        href: None,
        new_window: false,
    }]
}

fn para(text: &str, align: Option<&str>) -> Block {
    blk(
        BlockKind::Paragraph {
            runs: runs(text),
            align: align.map(str::to_owned),
        },
        vec![],
    )
}

fn state() -> EditorState {
    let tree = BlockTree::from_blocks(vec![
        blk(
            BlockKind::Heading {
                level: 2,
                runs: runs("Title"),
                align: Some("center".to_owned()),
            },
            vec![],
        ),
        para("Plain", None),
        para("Even", Some("justify")),
        blk(BlockKind::List { ordered: false }, vec![para("Item", None)]),
        blk(
            BlockKind::Quote {
                runs: runs("Quoted"),
            },
            vec![],
        ),
        blk(
            BlockKind::Code {
                language: None,
                source: "code".to_owned(),
            },
            vec![],
        ),
    ]);
    let schema = Rc::new(Schema::starter_kit());
    let doc = block_tree_json_to_node(&schema, &tree.to_json_value().unwrap(), &mut Figures::new())
        .expect("the editor takes the document");
    EditorState::create(schema, doc, default_plugins())
}

/// The position inside the textblock whose text is `text`, at its start.
fn inside(doc: &Node, text: &str) -> usize {
    let mut found = None;
    doc.nodes_between(0, doc.content_size(), &mut |node, pos, _| {
        if node.is_textblock() && found.is_none() {
            let own: String = (0..node.child_count())
                .filter_map(|i| node.child(i).text())
                .collect();
            if own == text {
                found = Some(pos + 1);
            }
        }
        true
    });
    found.unwrap_or_else(|| panic!("no block reads {text:?}"))
}

/// `st` with its caret at the start of `text`'s block.
fn caret(st: &EditorState, text: &str) -> EditorState {
    let at = Pos(inside(&st.doc, text));
    let mut tr = st.tr();
    tr.set_selection(Selection::cursor(at));
    st.apply(tr)
}

/// `st` with `from`'s block through `to`'s selected.
fn across(st: &EditorState, from: &str, to: &str) -> EditorState {
    let (a, b) = (inside(&st.doc, from), inside(&st.doc, to) + to.len());
    let mut tr = st.tr();
    tr.set_selection(Selection::text(Pos(a), Pos(b)));
    st.apply(tr)
}

/// The alignment of `text`'s block.
fn align_of(st: &EditorState, text: &str) -> Option<String> {
    let at = st.doc.resolve(Pos(inside(&st.doc, text))).unwrap();
    at.parent().attrs().get_str(ATTR).map(str::to_owned)
}

fn press(st: &EditorState, which: &str) -> EditorState {
    st.apply(align(st, which).expect("a transaction"))
}

#[test]
fn a_press_aligns_the_block_at_the_caret_and_a_second_takes_it_off() {
    let st = caret(&state(), "Plain");
    assert!(can_align(&st.doc, &st.selection));
    assert!(!is_aligned(&st.doc, &st.selection, "center"));

    let st = press(&st, "center");
    assert_eq!(align_of(&st, "Plain").as_deref(), Some("center"));
    assert!(is_aligned(&st.doc, &st.selection, "center"));
    // Only that block.
    assert_eq!(align_of(&st, "Title").as_deref(), Some("center"));
    assert_eq!(align_of(&st, "Even").as_deref(), Some("justify"));

    // Pressing it again goes back to the theme's own: no alignment, not `left`.
    let st = press(&st, "center");
    assert_eq!(align_of(&st, "Plain"), None);
    assert!(!is_aligned(&st.doc, &st.selection, "center"));
}

#[test]
fn another_alignment_replaces_the_one_on() {
    let st = press(&caret(&state(), "Title"), "right");
    assert_eq!(align_of(&st, "Title").as_deref(), Some("right"));
    // Left is an alignment of its own, not the same as none.
    let st = press(&st, "left");
    assert_eq!(align_of(&st, "Title").as_deref(), Some("left"));
}

#[test]
fn a_selection_across_blocks_aligns_each_paragraph_and_heading_but_not_a_quote() {
    let st = across(&state(), "Title", "code");
    let st = press(&st, "justify");
    for text in ["Title", "Plain", "Even", "Item"] {
        assert_eq!(align_of(&st, text).as_deref(), Some("justify"), "{text}");
    }
    // A quote is one block of text in Ferropress, with no alignment to keep.
    assert_eq!(align_of(&st, "Quoted"), None);
    assert!(is_aligned(&st.doc, &st.selection, "justify"));

    // Now on everywhere, so another press takes it off everywhere.
    let st = press(&st, "justify");
    for text in ["Title", "Plain", "Even", "Item"] {
        assert_eq!(align_of(&st, text), None, "{text}");
    }
}

#[test]
fn a_mixed_selection_is_not_aligned_and_a_press_aligns_all_of_it() {
    // "Title" is centred, "Plain" isn't: centre is not on for both.
    let st = across(&state(), "Title", "Plain");
    assert!(!is_aligned(&st.doc, &st.selection, "center"));
    let st = press(&st, "center");
    assert_eq!(align_of(&st, "Plain").as_deref(), Some("center"));
    assert_eq!(align_of(&st, "Title").as_deref(), Some("center"));
}

#[test]
fn nothing_to_align_in_a_quote_or_a_code_block() {
    for text in ["Quoted", "code"] {
        let st = caret(&state(), text);
        assert!(!can_align(&st.doc, &st.selection), "{text}");
        assert!(!is_aligned(&st.doc, &st.selection, "left"), "{text}");
        assert!(align(&st, "center").is_none(), "{text}");
    }
}

#[test]
fn what_the_buttons_set_saves_as_the_blocks_alignment() {
    let st = press(&caret(&state(), "Plain"), "right");
    let saved =
        ferropress_editor_bridge::node_to_block_tree_json(&st.doc, &Figures::new()).expect("saves");
    let saved = BlockTree::from_json_value(saved).unwrap();
    let BlockKind::Paragraph { align, .. } = &saved.blocks[1].kind else {
        panic!("{:#?}", saved.blocks[1]);
    };
    assert_eq!(align.as_deref(), Some("right"));
}
