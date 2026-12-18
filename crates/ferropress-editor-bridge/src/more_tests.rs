//! The read-more break through the bridge: a figure atom in the admin editor, kept
//! exactly with its link text, which the card's edit checks as a save would.

use ferropress_core::block::{Block, BlockKind, BlockTree, InlineRun};
use rinch_editor_core::Schema;
use rinch_editor_core::serialize::JsonAttr::Str;

use crate::figures::{FIGURE_KIND_ATTR, FIGURE_KIND_MORE, Figures};
use crate::more_edit::{holds_more, more, more_text, set_more_text};
use crate::{block_tree_json_to_node, block_tree_to_editor_doc, node_to_block_tree_json};

fn para(text: &str) -> Block {
    Block {
        uid: String::new(),
        kind: BlockKind::Paragraph {
            runs: vec![InlineRun {
                text: text.to_owned(),
                marks: Vec::new(),
                href: None,
                new_window: false,
                color: None,
            }],
            align: None,
            font_size: None,
        },
        children: Vec::new(),
        style: None,
    }
}

fn tree(text: Option<&str>) -> BlockTree {
    let mut brk = more();
    if let Some(text) = text {
        brk = set_more_text(&brk, text).expect("plain words");
    }
    BlockTree::from_blocks(vec![para("Lead."), brk, para("Rest.")])
}

fn kinds(tree: &BlockTree) -> Vec<BlockKind> {
    tree.blocks.iter().map(|b| b.kind.clone()).collect()
}

#[test]
fn a_break_is_a_figure_atom_in_the_editor() {
    let mut figures = Figures::new();
    let doc = block_tree_to_editor_doc(&tree(None), &mut figures);
    assert_eq!(doc.content[1].node_type, "embed");
    assert_eq!(
        doc.content[1].attrs.get(FIGURE_KIND_ATTR),
        Some(&Str(FIGURE_KIND_MORE.to_owned()))
    );
}

#[test]
fn a_break_survives_the_editor_with_its_words() {
    for text in [None, Some("Keep reading")] {
        let tree = tree(text);
        let mut figures = Figures::new();
        let node = block_tree_json_to_node(
            &Schema::starter_kit(),
            &tree.to_json_value().unwrap(),
            &mut figures,
        )
        .expect("the editor takes the document");
        assert!(holds_more(node.content()));
        let saved = node_to_block_tree_json(&node, &figures).expect("saves");
        let saved = BlockTree::from_json_value(saved).unwrap();
        assert_eq!(kinds(&saved), kinds(&tree));
        saved.validate().expect("valid, with fresh uids");
    }
}

#[test]
fn a_document_without_a_break_holds_none() {
    let tree = BlockTree::from_blocks(vec![para("Only.")]);
    let mut figures = Figures::new();
    let node = block_tree_json_to_node(
        &Schema::starter_kit(),
        &tree.to_json_value().unwrap(),
        &mut figures,
    )
    .unwrap();
    assert!(!holds_more(node.content()));
}

#[test]
fn the_cards_text_edit_keeps_what_a_save_keeps() {
    let brk = more();
    assert_eq!(more_text(&brk), Some(""));
    let worded = set_more_text(&brk, "  Keep reading  ").unwrap();
    assert_eq!(more_text(&worded), Some("Keep reading"));
    // Blank gives the words back to the theme.
    assert_eq!(
        set_more_text(&worded, "  ").unwrap().kind,
        BlockKind::more()
    );
    assert!(set_more_text(&brk, "two\nlines").is_err());
    assert!(set_more_text(&brk, "a --> b").is_err());
    let long = "x".repeat(ferropress_core::MORE_TEXT_MAX + 1);
    assert!(
        set_more_text(&brk, &long)
            .unwrap_err()
            .contains("at most 120")
    );
    assert!(set_more_text(&para("x"), "y").is_err());
    assert_eq!(more_text(&para("x")), None);
}
