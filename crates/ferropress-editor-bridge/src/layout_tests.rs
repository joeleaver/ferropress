//! Layouts and spacers through the bridge: as figure atoms in the admin editor
//! (kept exactly, nested layouts and images inside cells included), and on the
//! Markdown path as their cells' blocks, named in `markdown_omits`.

use ferropress_core::block::{Block, BlockKind, BlockTree, InlineRun};

use rinch_editor_core::Schema;

use crate::figures::{FIGURE_KIND_ATTR, FIGURE_KIND_LAYOUT, FIGURE_KIND_SPACER, Figures};
use crate::{block_tree_json_to_node, block_tree_to_editor_doc, node_to_block_tree_json};

const MEDIA: &str = "0f8c1c9a-1111-4222-8333-444455556666";

fn blk(kind: BlockKind, children: Vec<Block>) -> Block {
    Block {
        uid: String::new(),
        kind,
        children,
        style: None,
    }
}

fn para(text: &str) -> Block {
    blk(
        BlockKind::Paragraph {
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
        vec![],
    )
}

fn cell(size: Option<&str>, children: Vec<Block>) -> Block {
    blk(
        BlockKind::Cell {
            size: size.map(str::to_owned),
            size_medium: Some("50%".to_owned()),
            size_narrow: None,
            align: Some("center".to_owned()),
        },
        children,
    )
}

fn spacer() -> Block {
    blk(
        BlockKind::Spacer {
            height: "40px".to_owned(),
        },
        vec![],
    )
}

/// A two-cell layout: a heading, a paragraph and an image on the left, a nested
/// layout on the right.
fn layout() -> Block {
    let inner = blk(
        BlockKind::layout(),
        vec![cell(Some("auto"), vec![para("inner")]), cell(None, vec![])],
    );
    blk(
        BlockKind::Layout {
            gap: Some("2rem".to_owned()),
            row_gap: None,
            justify: Some("center".to_owned()),
            align: Some("start".to_owned()),
            wrap: true,
            stack: Some("medium".to_owned()),
            width: Some("wide".to_owned()),
        },
        vec![
            cell(
                Some("33.33%"),
                vec![
                    blk(
                        BlockKind::Heading {
                            level: 3,
                            runs: vec![InlineRun {
                                text: "Left".to_owned(),
                                marks: vec!["bold".to_owned()],
                                href: None,
                                new_window: false,
                                color: None,
                            }],
                            align: None,
                            font_size: None,
                        },
                        vec![],
                    ),
                    para("left text"),
                    blk(BlockKind::image(MEDIA, "pic"), vec![]),
                ],
            ),
            cell(Some("2fr"), vec![inner, spacer()]),
        ],
    )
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
fn a_layout_and_a_spacer_are_figure_atoms_in_the_editor() {
    let tree = BlockTree::from_blocks(vec![para("before"), layout(), spacer(), para("after")]);
    let mut figures = Figures::new();
    let doc = block_tree_to_editor_doc(&tree, &mut figures);
    let kinds: Vec<_> = doc
        .content
        .iter()
        .map(|n| (n.node_type.as_str(), n.attrs.get(FIGURE_KIND_ATTR).cloned()))
        .collect();
    use rinch_editor_core::serialize::JsonAttr::Str;
    assert_eq!(
        kinds,
        [
            ("paragraph", None),
            ("embed", Some(Str(FIGURE_KIND_LAYOUT.to_owned()))),
            ("embed", Some(Str(FIGURE_KIND_SPACER.to_owned()))),
            ("paragraph", None),
        ]
    );
    // The layout is held whole: cells, nested layout and all.
    assert_eq!(figures.len(), 2);
}

#[test]
fn layouts_survive_the_editor_exactly() {
    let tree = BlockTree::from_blocks(vec![para("before"), layout(), spacer(), para("after")]);
    let mut figures = Figures::new();
    let node = block_tree_json_to_node(
        &Schema::starter_kit(),
        &tree.to_json_value().unwrap(),
        &mut figures,
    )
    .expect("the editor takes the document");
    let saved = node_to_block_tree_json(&node, &figures).expect("saves");
    let saved = BlockTree::from_json_value(saved).unwrap();
    assert_eq!(no_uids(&saved.blocks), no_uids(&tree.blocks));
    saved.validate().expect("fresh uids, all distinct");
}

#[cfg(feature = "markdown")]
mod markdown {
    use super::*;
    use crate::markdown::block_tree_to_markdown;

    #[test]
    fn a_layout_is_written_as_its_cells_blocks_and_named_as_omitted() {
        let out = block_tree_to_markdown(&BlockTree::from_blocks(vec![
            para("before"),
            layout(),
            spacer(),
            para("after"),
        ]));
        assert_eq!(
            out.markdown,
            format!(
                "before\n\n### **Left**\n\nleft text\n\n![pic](/media/{MEDIA})\n\ninner\n\nafter"
            ),
        );
        let starts: Vec<&str> = out
            .omits
            .iter()
            .map(|o| o.split(';').next().unwrap_or_default())
            .collect();
        assert_eq!(
            starts,
            [
                "block 2: a layout (Markdown has no columns: its cells' blocks are written one \
                 after another, without the layout)",
                "block 3: a spacer (Markdown has no empty space)",
            ],
            "{:?}",
            out.omits
        );
        // `after` lined up again: nothing reported past the spacer.
    }
}
