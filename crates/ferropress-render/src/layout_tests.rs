//! The layout blocks' HTML: the documented markup, the hooks themes style, and what
//! a stored tree that breaks the save rules still renders as.

use ferropress_core::{Block, BlockKind, BlockTree, InlineRun};

use crate::{RenderMode, render};

fn block(kind: BlockKind, children: Vec<Block>) -> Block {
    Block {
        uid: "u".to_owned(),
        kind,
        children,
        style: None,
    }
}

fn para(text: &str) -> Block {
    block(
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
    block(
        BlockKind::Cell {
            size: size.map(str::to_owned),
            size_medium: None,
            size_narrow: None,
            align: None,
        },
        children,
    )
}

fn html(blocks: Vec<Block>) -> String {
    render(&BlockTree::from_blocks(blocks), RenderMode::Publish).into_string()
}

#[test]
fn a_plain_layout_is_cells_in_a_row_that_stacks_on_narrow_screens() {
    let out = html(vec![block(
        BlockKind::layout(),
        vec![cell(None, vec![para("a")]), cell(None, vec![para("b")])],
    )]);
    assert_eq!(
        out,
        "<div class=\"fp-layout\" data-stack=\"narrow\">\
         <div class=\"fp-cell\"><p>a</p></div>\
         <div class=\"fp-cell\"><p>b</p></div></div>"
    );
}

#[test]
fn every_option_becomes_its_hook() {
    let layout = BlockKind::Layout {
        gap: Some("2rem".into()),
        row_gap: Some("0".into()),
        justify: Some("space-between".into()),
        align: Some("center".into()),
        wrap: true,
        stack: Some("never".into()),
        width: Some("full".into()),
    };
    let sized = block(
        BlockKind::Cell {
            size: Some("33.33%".into()),
            size_medium: Some("50%".into()),
            size_narrow: Some("100%".into()),
            align: Some("end".into()),
        },
        vec![para("x")],
    );
    let out = html(vec![block(layout, vec![sized, cell(Some("auto"), vec![])])]);
    assert_eq!(
        out,
        "<div class=\"fp-layout\" data-stack=\"never\" data-justify=\"space-between\" \
         data-align=\"center\" data-wrap data-width=\"full\" style=\"--fp-gap:2rem;--fp-row-gap:0px\">\
         <div class=\"fp-cell\" data-size=\"33.33%\" data-size-medium=\"50%\" \
         data-size-narrow=\"100%\" data-align=\"end\" \
         style=\"--fp-cell-flex:0 1 calc(33.33% - 0.6667 * var(--fp-gap));\
         --fp-cell-flex-medium:0 1 calc(50% - 0.5 * var(--fp-gap));\
         --fp-cell-flex-narrow:0 1 100%\"><p>x</p></div>\
         <div class=\"fp-cell\" data-size=\"auto\" style=\"--fp-cell-flex:0 0 auto\"></div></div>"
    );
}

#[test]
fn layouts_nest_and_spacers_render_their_height() {
    let inner = block(
        BlockKind::layout(),
        vec![cell(Some("2fr"), vec![para("in")])],
    );
    let out = html(vec![
        block(BlockKind::layout(), vec![cell(None, vec![inner])]),
        block(
            BlockKind::Spacer {
                height: "40px".into(),
            },
            vec![],
        ),
    ]);
    assert!(
        out.contains(
            "<div class=\"fp-cell\"><div class=\"fp-layout\" data-stack=\"narrow\">\
             <div class=\"fp-cell\" data-size=\"2fr\" style=\"--fp-cell-flex:2 1 0%\"><p>in</p>"
        ),
        "{out}"
    );
    assert!(
        out.ends_with(
            "<div class=\"fp-spacer\" aria-hidden=\"true\" style=\"--fp-spacer-height:40px\"></div>"
        ),
        "{out}"
    );
}

#[test]
fn stored_values_never_reach_the_page_unparsed() {
    // A hand-stored tree with hostile values (refused on save): each is dropped, the
    // content stays, and nothing of the stored strings appears.
    let layout = BlockKind::Layout {
        gap: Some("1px;background:url(x)".into()),
        row_gap: Some("\"><script>".into()),
        justify: Some("\" onclick=\"x".into()),
        align: Some("middle".into()),
        wrap: false,
        stack: Some("<b>".into()),
        width: Some("wide\" onclick=\"x".into()),
    };
    let bad_cell = block(
        BlockKind::Cell {
            size: Some("calc(100% - 1px)".into()),
            size_medium: Some("50%\"".into()),
            size_narrow: None,
            align: Some("x".into()),
        },
        vec![para("kept")],
    );
    let out = html(vec![
        block(layout, vec![bad_cell]),
        block(
            BlockKind::Spacer {
                height: "1px\" onload=\"x".into(),
            },
            vec![],
        ),
    ]);
    assert_eq!(
        out,
        "<div class=\"fp-layout\" data-stack=\"narrow\"><div class=\"fp-cell\"><p>kept</p></div></div>\
         <div class=\"fp-spacer\" aria-hidden=\"true\"></div>"
    );
}

#[test]
fn broken_structure_keeps_its_content() {
    // A paragraph straight in a layout gets a plain cell; a loose cell is its
    // content; an empty layout is nothing.
    let out = html(vec![
        block(BlockKind::layout(), vec![para("loose")]),
        cell(Some("50%"), vec![para("orphan")]),
        block(BlockKind::layout(), vec![]),
    ]);
    assert_eq!(
        out,
        "<div class=\"fp-layout\" data-stack=\"narrow\"><div class=\"fp-cell\"><p>loose</p></div></div>\
         <p>orphan</p>"
    );
}
