//! Buttons through the bridge: a figure atom in the admin editor, kept exactly
//! (in a layout's cell too), and on the Markdown path a link alone in its
//! paragraph, named in `markdown_omits`.

use ferropress_core::block::{Block, BlockKind, BlockTree, InlineRun};
use rinch_editor_core::Schema;
use rinch_editor_core::serialize::JsonAttr::Str;

use crate::figures::{FIGURE_KIND_ATTR, FIGURE_KIND_BUTTON, Figures};
use crate::{block_tree_json_to_node, block_tree_to_editor_doc, node_to_block_tree_json};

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

fn button() -> Block {
    blk(
        BlockKind::Button {
            label: "Book a call".to_owned(),
            href: "https://example.com/book".to_owned(),
            align: Some("center".to_owned()),
            new_window: true,
        },
        vec![],
    )
}

fn tree() -> BlockTree {
    let row = blk(
        BlockKind::layout(),
        vec![
            blk(BlockKind::cell(), vec![button()]),
            blk(
                BlockKind::cell(),
                vec![blk(BlockKind::button("More", "/more"), vec![])],
            ),
        ],
    );
    BlockTree::from_blocks(vec![para("before"), button(), row, para("after")])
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
fn a_button_is_a_figure_atom_in_the_editor() {
    let mut figures = Figures::new();
    let doc = block_tree_to_editor_doc(&tree(), &mut figures);
    assert_eq!(doc.content[1].node_type, "embed");
    assert_eq!(
        doc.content[1].attrs.get(FIGURE_KIND_ATTR),
        Some(&Str(FIGURE_KIND_BUTTON.to_owned()))
    );
}

#[test]
fn buttons_survive_the_editor_exactly() {
    let tree = tree();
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
    saved.validate().expect("valid, with fresh uids");
}

#[cfg(feature = "markdown")]
#[test]
fn a_button_is_written_as_its_link_and_named_as_omitted() {
    use crate::markdown::block_tree_to_markdown;
    let out = block_tree_to_markdown(&BlockTree::from_blocks(vec![
        para("before"),
        button(),
        para("after"),
    ]));
    assert_eq!(
        out.markdown,
        "before\n\n[Book a call](https://example.com/book)\n\nafter"
    );
    let starts: Vec<&str> = out
        .omits
        .iter()
        .map(|o| o.split(';').next().unwrap_or_default())
        .collect();
    assert_eq!(
        starts,
        [
            "block 2: a button (Markdown has no buttons: it is written as its link, alone in a \
          paragraph, without its alignment, new-window setting or style)"
        ],
        "{:?}",
        out.omits
    );
}
