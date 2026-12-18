//! A paragraph's or heading's `font_size` through the bridge: the editor's own
//! [`FONT_SIZE_ATTR`] both ways (in a list item too, and beside an alignment), dropped for
//! a value that is no size's name, and on the Markdown path named in `markdown_omits`.

use ferropress_core::block::{Block, BlockKind, BlockTree, InlineRun};
use rinch_editor_core::Schema;
use rinch_editor_core::serialize::JsonAttr::Str;

use crate::figures::Figures;
use crate::{
    FONT_SIZE_ATTR, block_tree_json_to_node, block_tree_to_editor_doc, editor_doc_to_block_tree,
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

fn para(text: &str, size: Option<&str>) -> Block {
    blk(
        BlockKind::Paragraph {
            runs: runs(text),
            align: None,
            font_size: size.map(str::to_owned),
        },
        vec![],
    )
}

fn heading(text: &str, align: Option<&str>, size: Option<&str>) -> Block {
    blk(
        BlockKind::Heading {
            level: 2,
            runs: runs(text),
            align: align.map(str::to_owned),
            font_size: size.map(str::to_owned),
        },
        vec![],
    )
}

fn tree() -> BlockTree {
    BlockTree::from_blocks(vec![
        heading("Title", Some("center"), Some("x-large")),
        para("Plain", None),
        para("Intro", Some("2xl")),
        blk(
            BlockKind::List { ordered: true },
            vec![para("Item", Some("small"))],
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
fn a_size_is_an_attribute_of_the_editors_node() {
    let doc = block_tree_to_editor_doc(&tree(), &mut Figures::new());
    assert_eq!(
        doc.content[0].attrs.get(FONT_SIZE_ATTR),
        Some(&Str("x-large".to_owned()))
    );
    assert_eq!(doc.content[1].attrs.get(FONT_SIZE_ATTR), None);
}

#[test]
fn a_size_survives_the_editor_exactly() {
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
fn a_value_that_is_no_sizes_name_is_dropped() {
    let mut doc = block_tree_to_editor_doc(
        &BlockTree::from_blocks(vec![para("odd", None)]),
        &mut Figures::new(),
    );
    doc.content[0]
        .attrs
        .insert(FONT_SIZE_ATTR.to_owned(), Str("22 px".to_owned()));
    let saved = editor_doc_to_block_tree(&doc, &Figures::new()).expect("saves");
    assert_eq!(no_uids(&saved.blocks), [para("odd", None)]);
}

#[cfg(feature = "markdown")]
#[test]
fn markdown_keeps_the_text_and_names_the_size() {
    use crate::markdown::block_tree_to_markdown;
    let out = block_tree_to_markdown(&BlockTree::from_blocks(vec![
        heading("Title", Some("center"), Some("x-large")),
        para("Intro", Some("large")),
        para("Plain", None),
    ]));
    assert_eq!(out.markdown, "## Title\n\nIntro\n\nPlain");
    let starts: Vec<&str> = out
        .omits
        .iter()
        .map(|o| o.split(';').next().unwrap_or_default())
        .collect();
    assert_eq!(
        starts,
        [
            "block 1: the heading alignment `center` and font size `x-large` (Markdown has \
             neither: the text is kept)",
            "block 2: the paragraph font size `large` (Markdown has no sizes: the text is kept)",
        ],
        "{:?}",
        out.omits
    );
}
