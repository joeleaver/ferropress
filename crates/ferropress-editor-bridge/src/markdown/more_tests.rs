//! The read-more break in Markdown: a fence in the `fp:more` language holding its link
//! text, kept both ways; one inside a list is read, then refused by the save.

use ferropress_core::block::{Block, BlockKind, BlockTree, InlineRun};

use super::{block_tree_to_markdown, markdown_to_block_tree};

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

fn more(text: Option<&str>) -> Block {
    Block {
        uid: String::new(),
        kind: BlockKind::More {
            text: text.map(str::to_owned),
        },
        children: Vec::new(),
        style: None,
    }
}

fn kinds(tree: &BlockTree) -> Vec<BlockKind> {
    tree.blocks.iter().map(|b| b.kind.clone()).collect()
}

#[test]
fn a_break_round_trips_with_and_without_its_words() {
    for (text, fence) in [
        (None, "```fp:more\n"),
        (Some("Keep reading"), "```fp:more\nKeep reading\n```"),
    ] {
        let tree = BlockTree::from_blocks(vec![para("Lead."), more(text), para("Rest.")]);
        let out = block_tree_to_markdown(&tree);
        assert!(out.complete, "{:?}\n{}", out.omits, out.markdown);
        assert!(out.markdown.contains(fence), "{}", out.markdown);
        let back = markdown_to_block_tree(&out.markdown).expect("reads back");
        assert_eq!(kinds(&back), kinds(&tree));
        back.validate().expect("a save keeps it");
    }
}

#[test]
fn an_agent_writes_a_break_as_its_fence() {
    let md = "Lead.\n\n```fp:more\n  Read the rest  \n```\n\nRest.\n";
    let tree = markdown_to_block_tree(md).expect("reads");
    assert_eq!(tree.more_at(), Some(1));
    assert_eq!(tree.more_text(), Some("Read the rest"));
    tree.validate().expect("a save keeps it");
}

#[test]
fn a_break_in_a_list_reads_but_a_save_refuses_it() {
    let md = "- one\n- ```fp:more\n  ```\n";
    let tree = markdown_to_block_tree(md).expect("reads");
    let err = tree.validate().unwrap_err().to_string();
    assert!(err.contains("top level"), "{err}");
}

#[test]
fn words_on_two_lines_read_but_a_save_refuses_them() {
    let tree = markdown_to_block_tree("```fp:more\nKeep\nreading\n```\n").expect("reads");
    let err = tree.validate().unwrap_err().to_string();
    assert!(err.contains("one line"), "{err}");
}
