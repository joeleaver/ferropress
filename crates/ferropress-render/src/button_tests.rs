//! The button block's HTML: its link, alignment and new-window flag, and what a
//! stored value the renderer can't trust becomes.

use ferropress_core::{Block, BlockKind, BlockTree};

use crate::{RenderMode, render};

fn html(kind: BlockKind) -> String {
    let block = Block {
        uid: "u".to_owned(),
        kind,
        children: Vec::new(),
        style: None,
    };
    render(&BlockTree::from_blocks(vec![block]), RenderMode::Publish).into_string()
}

fn button(label: &str, href: &str, align: Option<&str>, new_window: bool) -> BlockKind {
    BlockKind::Button {
        label: label.to_owned(),
        href: href.to_owned(),
        align: align.map(str::to_owned),
        new_window,
    }
}

#[test]
fn a_button_is_a_link_in_an_aligned_wrapper() {
    assert_eq!(
        html(button(
            "Read <more>",
            "/about?a=1&b=2",
            Some("center"),
            false
        )),
        "<div class=\"fp-button-wrap fp-button-center\">\
         <a class=\"fp-button\" href=\"/about?a=1&amp;b=2\">Read &lt;more&gt;</a></div>"
    );
}

#[test]
fn a_new_window_button_opens_with_noopener() {
    assert_eq!(
        html(button("Go", "https://example.com/", None, true)),
        "<div class=\"fp-button-wrap\">\
         <a class=\"fp-button\" href=\"https://example.com/\" target=\"_blank\" rel=\"noopener\">Go</a></div>"
    );
}

#[test]
fn an_untrusted_link_or_alignment_is_left_out() {
    // Refused on save; a hand-stored tree still renders, without the link.
    assert_eq!(
        html(button("Go", "javascript:alert(1)", Some("sideways"), true)),
        "<div class=\"fp-button-wrap\"><span class=\"fp-button\">Go</span></div>"
    );
    assert_eq!(
        html(button("Go", "", None, false)),
        "<div class=\"fp-button-wrap\"><span class=\"fp-button\">Go</span></div>"
    );
    assert_eq!(html(button("  ", "/x", None, false)), "");
}

#[test]
fn every_alignment_has_its_class() {
    for align in ferropress_core::BUTTON_ALIGNMENTS {
        assert!(
            html(button("Go", "/x", Some(align), false))
                .starts_with(&format!("<div class=\"fp-button-wrap fp-button-{align}\">")),
            "{align}"
        );
    }
}
