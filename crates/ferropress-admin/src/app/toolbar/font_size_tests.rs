//! The Size menu's entries and transactions, on [`test_doc`](super::super::test_doc):
//! "Title" is `x-large`, "Even" is `huge`, the rest the theme's own size.

use ferropress_core::block::{BlockKind, BlockTree};
use ferropress_editor_bridge::Figures;

use super::super::test_doc::{across, attr_of, caret, state};
use super::*;

fn theme() -> Vec<FontSizeOption> {
    [("small", "Small"), ("x-large", "")]
        .map(|(name, label)| FontSizeOption {
            name: name.to_owned(),
            label: label.to_owned(),
        })
        .to_vec()
}

fn at(text: &str) -> Current {
    let st = caret(&state(), text);
    current(&st.doc, &st.selection)
}

fn labels(now: &Current) -> Vec<String> {
    choices(&theme(), now)
        .into_iter()
        .map(|c| c.label)
        .collect()
}

#[test]
fn the_menu_lists_the_themes_sizes_in_its_order() {
    // A size with no label reads as its name.
    let all = ["Default size", "Small", "x-large"];
    for now in [at("Title"), at("Plain"), at("Quoted"), Current::Mixed] {
        assert_eq!(labels(&now), all, "{now:?}");
        assert_eq!(missing(&theme(), &now), None);
    }
}

#[test]
fn a_size_the_theme_lacks_is_listed_as_such() {
    let now = at("Even");
    assert_eq!(now, Current::One(Some("huge".to_owned())));
    assert_eq!(
        labels(&now),
        [
            "Default size",
            "Small",
            "x-large",
            "huge (not in this theme)"
        ]
    );
    assert_eq!(missing(&theme(), &now), Some("huge"));
}

#[test]
fn nothing_to_choose_and_nothing_set_leaves_the_menu_out() {
    assert!(choices(&[], &at("Plain")).is_empty());
    assert!(choices(&[], &at("code")).is_empty());
    // Text with a size can still be put back to the theme's own.
    assert_eq!(choices(&[], &at("Title")).len(), 2);
    assert_eq!(choices(&[], &Current::Mixed).len(), 1);
}

#[test]
fn the_selections_size_is_read_from_each_paragraph_and_heading() {
    assert_eq!(at("Title"), Current::One(Some("x-large".to_owned())));
    assert_eq!(at("Item"), Current::One(None));
    assert_eq!(at("Quoted"), Current::Nothing);
    assert_eq!(at("code"), Current::Nothing);
    let st = across(&state(), "Title", "Plain");
    assert_eq!(current(&st.doc, &st.selection), Current::Mixed);
}

#[test]
fn a_choice_sizes_every_paragraph_and_heading_selected_and_default_takes_it_off() {
    let st = across(&state(), "Title", "code");
    let st = st.apply(resize(&st, Some("small")).expect("a transaction"));
    for text in ["Title", "Plain", "Even", "Item"] {
        assert_eq!(
            attr_of(&st, text, FONT_SIZE_ATTR).as_deref(),
            Some("small"),
            "{text}"
        );
    }
    // A quote is one block of text in Ferropress, with no size to keep.
    assert_eq!(attr_of(&st, "Quoted", FONT_SIZE_ATTR), None);
    // The alignment beside it stays.
    assert_eq!(
        attr_of(&st, "Title", "text_align").as_deref(),
        Some("center")
    );
    assert!(resize(&st, Some("small")).is_none(), "nothing to change");

    let st = st.apply(resize(&st, None).expect("a transaction"));
    for text in ["Title", "Plain", "Even", "Item"] {
        assert_eq!(attr_of(&st, text, FONT_SIZE_ATTR), None, "{text}");
    }
}

#[test]
fn nothing_to_size_in_a_quote_or_a_code_block() {
    for text in ["Quoted", "code"] {
        assert!(
            resize(&caret(&state(), text), Some("small")).is_none(),
            "{text}"
        );
    }
}

#[test]
fn a_chosen_size_saves_as_the_blocks_font_size() {
    let st = caret(&state(), "Plain");
    let st = st.apply(resize(&st, Some("small")).expect("a transaction"));
    let saved =
        ferropress_editor_bridge::node_to_block_tree_json(&st.doc, &Figures::new()).expect("saves");
    let saved = BlockTree::from_json_value(saved).unwrap();
    let BlockKind::Paragraph { font_size, .. } = &saved.blocks[1].kind else {
        panic!("{:#?}", saved.blocks[1]);
    };
    assert_eq!(font_size.as_deref(), Some("small"));
}
