//! The link popover's transaction, on a paragraph with a link to another page and one
//! that opens in a new tab.

use std::rc::Rc;

use ferropress_core::block::{Block, BlockKind, BlockTree, InlineRun};
use ferropress_editor_bridge::{Figures, block_tree_json_to_node, node_to_block_tree_json};
use rinch_editor_core::{EditorState, Pos, Schema, Selection, default_plugins};

use super::*;

fn run(text: &str, href: Option<&str>, new_window: bool) -> InlineRun {
    InlineRun {
        text: text.to_owned(),
        marks: Vec::new(),
        href: href.map(str::to_owned),
        new_window,
        color: None,
    }
}

/// "See Ann and Bob.", Ann a plain link and Bob one that opens in a new tab.
fn runs() -> Vec<InlineRun> {
    vec![
        run("See ", None, false),
        run("Ann", Some("/ann"), false),
        run(" and ", None, false),
        run("Bob", Some("https://bob.example/"), true),
        run(".", None, false),
    ]
}

/// The paragraph in an editor, with `from..to` of its text selected.
fn state(from: usize, to: usize) -> EditorState {
    let tree = BlockTree::from_blocks(vec![Block {
        uid: String::new(),
        kind: BlockKind::Paragraph {
            runs: runs(),
            align: None,
            font_size: None,
        },
        children: Vec::new(),
        style: None,
    }]);
    let schema = Rc::new(Schema::starter_kit());
    let doc = block_tree_json_to_node(&schema, &tree.to_json_value().unwrap(), &mut Figures::new())
        .expect("the editor takes the document");
    let mut state = EditorState::create(schema, doc, default_plugins());
    state.selection = select(from, to);
    state
}

/// `from..to` of the paragraph's text (which starts at position 1).
fn select(from: usize, to: usize) -> Selection {
    Selection::text(Pos(from + 1), Pos(to + 1))
}

/// The paragraph's runs as they are saved after `tr`.
fn saved(state: &EditorState, tr: Transaction) -> Vec<InlineRun> {
    let next = state.apply(tr);
    let tree = node_to_block_tree_json(&next.doc, &Figures::new()).expect("saves");
    let mut tree = BlockTree::from_json_value(tree).unwrap();
    match tree.blocks.remove(0).kind {
        BlockKind::Paragraph { runs, .. } => runs,
        other => panic!("not a paragraph: {other:?}"),
    }
}

#[test]
fn the_box_shows_the_first_link_in_the_range() {
    let doc = state(0, 1).doc;
    assert!(!opens_new_tab(&doc, &select(0, 3)), "no link");
    assert!(!opens_new_tab(&doc, &select(4, 7)), "a plain link");
    assert!(opens_new_tab(&doc, &select(12, 15)), "a new tab");
    assert!(
        !opens_new_tab(&doc, &select(0, 16)),
        "both: the first one, whose address is shown"
    );
}

#[test]
fn turning_it_on_and_off_changes_only_that_link() {
    let on = state(4, 7);
    let mut want = runs();
    want[1].new_window = true;
    assert_eq!(saved(&on, link(&on, "/ann", true).unwrap()), want);

    let off = state(12, 15);
    let mut want = runs();
    want[3].new_window = false;
    let tr = link(&off, "https://bob.example/", false).unwrap();
    assert_eq!(saved(&off, tr), want);
}

#[test]
fn plain_text_is_linked_and_a_link_in_the_range_replaced() {
    let all = state(0, 16);
    let tr = link(&all, "/people", true).unwrap();
    assert_eq!(
        saved(&all, tr),
        [run("See Ann and Bob.", Some("/people"), true)]
    );
}

#[test]
fn nothing_selected_is_nothing_to_link() {
    assert!(link(&state(5, 5), "/ann", true).is_none());
}
