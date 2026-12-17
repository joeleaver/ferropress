//! The alignment buttons' transactions, on [`test_doc`](super::super::test_doc): every
//! kind of block they meet.

use ferropress_core::block::{BlockKind, BlockTree};
use ferropress_editor_bridge::Figures;
use rinch_editor_core::EditorState;

use super::super::test_doc::{across, attr_of, caret, state};
use super::*;

/// The alignment of `text`'s block.
fn align_of(st: &EditorState, text: &str) -> Option<String> {
    attr_of(st, text, ATTR)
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
