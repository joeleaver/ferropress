//! A paragraph's or heading's `align` through the bridge: the editor's `text_align`
//! both ways (in a list item too), dropped where the editor has no place for it (a
//! paragraph in a quote) or for a value core doesn't allow, and on the Markdown path
//! named in `markdown_omits`.

use ferropress_core::block::{Block, BlockKind, BlockTree, InlineRun};
use rinch_editor_core::Schema;
use rinch_editor_core::serialize::JsonAttr::Str;

use crate::figures::Figures;
use crate::{
    block_tree_json_to_node, block_tree_to_editor_doc, editor_doc_to_block_tree,
    node_to_block_tree_json,
};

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
        color: None,
    }]
}

fn para(text: &str, align: Option<&str>) -> Block {
    blk(
        BlockKind::Paragraph {
            runs: runs(text),
            align: align.map(str::to_owned),
            font_size: None,
        },
        vec![],
    )
}

fn heading(text: &str, align: Option<&str>) -> Block {
    blk(
        BlockKind::Heading {
            level: 3,
            runs: runs(text),
            align: align.map(str::to_owned),
            font_size: None,
        },
        vec![],
    )
}

fn tree() -> BlockTree {
    BlockTree::from_blocks(vec![
        heading("Cards", Some("center")),
        para("Plain", None),
        para("Even", Some("justify")),
        blk(
            BlockKind::List { ordered: false },
            vec![para("Item", Some("right"))],
        ),
    ])
}

fn no_uids(blocks: &[Block]) -> Vec<Block> {
    blocks
        .iter()
        .map(|b| Block {
            uid: String::new(),
            kind: b.kind.clone(),
            children: no_uids(&b.children),
            style: b.style.clone(),
        })
        .collect()
}

#[test]
fn alignment_is_the_editors_text_align() {
    let doc = block_tree_to_editor_doc(&tree(), &mut Figures::new());
    assert_eq!(
        doc.content[0].attrs.get("text_align"),
        Some(&Str("center".to_owned()))
    );
    // Unset is left unset: the theme's default, not `left`.
    assert_eq!(doc.content[1].attrs.get("text_align"), None);
}

#[test]
fn alignment_survives_the_editor_exactly() {
    let tree = tree();
    let figures = &mut Figures::new();
    let node = block_tree_json_to_node(
        &Schema::starter_kit(),
        &tree.to_json_value().unwrap(),
        figures,
    )
    .expect("the editor takes the document");
    let saved = node_to_block_tree_json(&node, figures).expect("saves");
    let saved = BlockTree::from_json_value(saved).unwrap();
    assert_eq!(no_uids(&saved.blocks), no_uids(&tree.blocks));
    saved.validate().expect("valid");
}

#[test]
fn an_alignment_ferropress_has_no_place_for_is_dropped() {
    let mut doc = block_tree_to_editor_doc(
        &BlockTree::from_blocks(vec![para("odd", None)]),
        &mut Figures::new(),
    );
    doc.content[0]
        .attrs
        .insert("text_align".to_owned(), Str("start".to_owned()));
    let saved = editor_doc_to_block_tree(&doc, &Figures::new()).expect("saves");
    assert_eq!(no_uids(&saved.blocks), [para("odd", None)]);
}

#[cfg(feature = "markdown")]
#[test]
fn markdown_keeps_the_text_and_names_the_alignment() {
    use crate::markdown::block_tree_to_markdown;
    let out = block_tree_to_markdown(&BlockTree::from_blocks(vec![
        heading("Cards", Some("center")),
        para("Plain", None),
    ]));
    assert_eq!(out.markdown, "### Cards\n\nPlain");
    let starts: Vec<&str> = out
        .omits
        .iter()
        .map(|o| o.split(';').next().unwrap_or_default())
        .collect();
    assert_eq!(
        starts,
        ["block 1: the heading alignment `center` (Markdown has no alignment: the text is kept)"],
        "{:?}",
        out.omits
    );
}
