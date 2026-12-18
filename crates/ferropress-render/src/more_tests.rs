//! The read-more break: nothing on the page but its anchor, whose id carries the body's
//! prefix in a listing; and the lead, the blocks before it, as whole elements.

use ferropress_core::{Block, BlockKind, BlockTree, InlineRun};

use crate::{Embeds, RenderMode, render, render_embeds};

fn para(text: &str) -> Block {
    Block {
        uid: text.to_owned(),
        kind: BlockKind::Paragraph {
            runs: vec![InlineRun {
                text: text.to_owned(),
                marks: vec!["bold".to_owned()],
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
        uid: "m".to_owned(),
        kind: BlockKind::More {
            text: text.map(str::to_owned),
        },
        children: Vec::new(),
        style: None,
    }
}

#[test]
fn a_break_is_its_anchor_alone_whatever_its_words() {
    let tree = BlockTree::from_blocks(vec![para("one"), more(Some("Keep reading")), para("two")]);
    assert_eq!(
        render(&tree, RenderMode::Publish).as_str(),
        "<p><strong>one</strong></p><span id=\"more\" class=\"fp-more\"></span>\
         <p><strong>two</strong></p>"
    );
}

#[test]
fn in_a_listing_the_anchor_carries_the_rows_prefix() {
    let tree = BlockTree::from_blocks(vec![para("one"), more(None)]);
    let embeds = Embeds {
        id_prefix: "12-",
        ..Embeds::none()
    };
    assert_eq!(
        render_embeds(&tree, RenderMode::Publish, &embeds).as_str(),
        "<p><strong>one</strong></p><span id=\"12-more\" class=\"fp-more\"></span>"
    );
}

#[test]
fn the_lead_renders_whole_blocks_and_no_anchor() {
    let tree = BlockTree::from_blocks(vec![para("one"), para("two"), more(None), para("three")]);
    let lead = render(&tree.lead().expect("a break"), RenderMode::Publish);
    assert_eq!(
        lead.as_str(),
        "<p><strong>one</strong></p><p><strong>two</strong></p>"
    );
}
