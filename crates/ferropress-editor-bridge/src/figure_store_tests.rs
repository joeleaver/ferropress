//! The figure store's lifetime and its clipboard: what [`Figures::collect`] keeps
//! (the document and its undo history), and a figure copied in one tab and pasted
//! into another (another store), through rinch's own html copy and paste parser.

use std::rc::Rc;

use ferropress_core::block::{Block, BlockKind, BlockTree};
use rinch_editor_core::plugins::HistoryPlugin;
use rinch_editor_core::plugins::history::undo;
use rinch_editor_core::serialize::html::{clipboard_slice, slice_to_html};
use rinch_editor_core::{AttrValue, EditorState, Schema};

use crate::figure_clipboard::{PasteRefusal, figure_keys_in_html, media_of};
use crate::figures::{FIGURE_REF_ATTR, Figures, figure_keys};
use crate::{block_tree_json_to_node, node_to_block_tree_json};

const MEDIA: &str = "0f8c1c9a-1111-4222-8333-444455556666";

fn image(media: &str) -> Block {
    Block {
        uid: uuid::Uuid::new_v4().to_string(),
        kind: BlockKind::image(media, "a dot"),
        children: Vec::new(),
        style: None,
    }
}

fn gallery(images: Vec<Block>) -> Block {
    Block {
        uid: uuid::Uuid::new_v4().to_string(),
        kind: BlockKind::Gallery {
            columns: None,
            enlarge: false,
        },
        children: images,
        style: None,
    }
}

/// An editor state with undo history over `blocks`, its figures held in `figures`.
fn editor(blocks: Vec<Block>, figures: &mut Figures) -> EditorState {
    let schema = Schema::starter_kit();
    let doc = block_tree_json_to_node(
        &schema,
        &BlockTree::from_blocks(blocks).to_json_value().unwrap(),
        figures,
    )
    .unwrap();
    EditorState::create(Rc::new(schema), doc, vec![Rc::new(HistoryPlugin::new())])
}

/// Point the figure atom at the top of the document at `key`: what a card edit does.
fn repoint(state: &EditorState, key: &str) -> EditorState {
    let mut tr = state.tr();
    tr.set_node_attr(0, FIGURE_REF_ATTR, AttrValue::from(key))
        .unwrap();
    state.apply(tr)
}

fn keys_of(state: &EditorState) -> Vec<String> {
    figure_keys(state.doc.content())
}

#[test]
fn collect_keeps_the_document_and_what_undo_and_redo_reach_and_drops_the_rest() {
    let mut figures = Figures::new();
    let state = editor(vec![image(MEDIA)], &mut figures);
    let first = keys_of(&state)[0].clone();
    // Two card edits: the atom points at `second`, then at `third`.
    let second = figures.hold(image("second")).unwrap();
    let state = repoint(&state, &second);
    let third = figures.hold(image("third")).unwrap();
    let state = repoint(&state, &third);
    // One undo: `third` is reachable by redo only.
    let mut undone = None;
    assert!(undo()(&state, Some(&mut |tr| undone = Some(tr))));
    let state = state.apply(undone.unwrap());
    assert_eq!(keys_of(&state), std::slice::from_ref(&second));
    // Held but never placed (a card edit that was abandoned).
    let stray = figures.hold(image("stray")).unwrap();

    // The first collection keeps what was held since the last one.
    assert_eq!(figures.collect(&state), 0);
    assert!(figures.holds(&stray));
    // The second drops the stray entry and keeps every key undo and redo reach.
    assert_eq!(figures.collect(&state), 1);
    assert!(!figures.holds(&stray));
    for key in [&first, &second, &third] {
        assert!(figures.holds(key), "{key} dropped");
    }

    // A load starts a new history: only the new document's figures stay.
    let loaded = editor(vec![image("next")], &mut figures);
    figures.collect(&loaded);
    figures.collect(&loaded);
    assert_eq!(figures.len(), 1);
    assert!(figures.holds(&keys_of(&loaded)[0]));
}

#[test]
fn the_store_asks_to_be_collected_once_it_has_doubled() {
    let mut figures = Figures::new();
    let state = editor(vec![image(MEDIA)], &mut figures);
    while !figures.wants_collect() {
        figures.hold(image(MEDIA)).unwrap();
    }
    let asked_at = figures.len();
    figures.collect(&state); // everything is young: all kept
    figures.collect(&state); // now only the document's figure
    assert_eq!(figures.len(), 1);
    assert!(!figures.wants_collect());
    assert!(asked_at >= 64, "asked at {asked_at}");
}

/// Copy the whole document of `state` as rinch copies a selection: its html.
fn copied_html(state: &EditorState) -> String {
    let end = state.doc.content().size();
    slice_to_html(&clipboard_slice(&state.doc, 0, end).unwrap())
}

#[test]
fn a_figure_copied_in_one_tab_pastes_into_another_with_its_block() {
    let mut there = Figures::new();
    let state = editor(
        vec![gallery(vec![image(MEDIA), image("second")])],
        &mut there,
    );
    let html = copied_html(&state);
    let schema = Schema::starter_kit();
    let keys = figure_keys_in_html(&schema, &html);
    assert_eq!(keys, keys_of(&state), "the html names the copied figure");
    let payload = there.clipboard_payload(&keys).expect("a payload");

    // In this tab, the same tab's paste needs nothing; another tab's adopts it.
    assert_eq!(there.pasted_figures(&keys, Some(&payload)), Ok(Vec::new()));
    let mut here = Figures::new();
    let pasted = here.pasted_figures(&keys, Some(&payload)).unwrap();
    assert_eq!(pasted.len(), 1);
    assert_eq!(media_of(&pasted[0].1), [MEDIA, "second"]);
    for (key, block) in pasted {
        assert!(here.adopt(key, block));
    }
    // The pasted document now saves with the gallery, exactly.
    let saved = node_to_block_tree_json(&state.doc, &here).unwrap();
    let tree = BlockTree::from_json_value(saved).unwrap();
    assert_eq!(tree.blocks.len(), 1);
    assert_eq!(tree.blocks[0].children.len(), 2);
}

#[test]
fn a_figure_pasted_without_a_valid_block_is_refused() {
    let mut there = Figures::new();
    let state = editor(vec![image(MEDIA)], &mut there);
    let keys = figure_keys_in_html(&Schema::starter_kit(), &copied_html(&state));
    let here = Figures::new();
    assert_eq!(
        here.pasted_figures(&keys, None),
        Err(PasteRefusal::NotCarried)
    );
    assert_eq!(
        here.pasted_figures(&keys, Some("not json")),
        Err(PasteRefusal::NotCarried)
    );
    // A carried block that a save would refuse: an empty gallery.
    let empty = serde_json::json!({ keys[0].clone(): gallery(Vec::new()) }).to_string();
    let refused = here.pasted_figures(&keys, Some(&empty)).unwrap_err();
    assert!(
        matches!(&refused, PasteRefusal::Invalid(why) if why.contains("gallery")),
        "{refused:?}"
    );
    // Not a figure at all.
    let para = Block {
        uid: "p".to_owned(),
        kind: BlockKind::Paragraph {
            runs: Vec::new(),
            align: None,
            font_size: None,
        },
        children: Vec::new(),
        style: None,
    };
    let not_figure = serde_json::json!({ keys[0].clone(): para }).to_string();
    assert!(matches!(
        here.pasted_figures(&keys, Some(&not_figure)),
        Err(PasteRefusal::Invalid(_))
    ));
}
