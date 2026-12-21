//! A block's theme style: one `fp-style-<name>` class on its outermost element, for
//! each kind that takes one, and nothing for a value the renderer can't trust.

use ferropress_core::{Block, BlockKind, BlockTree, InlineRun};

use crate::{RenderMode, render};

fn styled(kind: BlockKind, style: Option<&str>, children: Vec<Block>) -> Block {
    Block {
        uid: String::new(),
        kind,
        style: style.map(str::to_owned),
        children,
    }
}

fn html(blocks: Vec<Block>) -> String {
    render(&BlockTree::from_blocks(blocks), RenderMode::Publish).into_string()
}

fn image(style: Option<&str>) -> Block {
    styled(
        BlockKind::Image {
            media: "m1".to_owned(),
            alt: String::new(),
            caption: Vec::new(),
            align: None,
            href: None,
            width: None,
            enlarge: false,
        },
        style,
        vec![],
    )
}

fn para(text: &str) -> Block {
    styled(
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
        None,
        vec![],
    )
}

#[test]
fn each_kind_that_takes_a_style_wears_it_as_a_class() {
    let layout = styled(
        BlockKind::Layout {
            gap: None,
            row_gap: None,
            justify: None,
            align: None,
            wrap: false,
            stack: None,
            width: None,
        },
        Some("band"),
        vec![
            styled(BlockKind::cell(), Some("card"), vec![para("One")]),
            styled(BlockKind::cell(), None, vec![para("Two")]),
        ],
    );
    let out = html(vec![layout]);
    assert!(
        out.starts_with("<div class=\"fp-layout fp-style-band\" data-stack=\"narrow\">"),
        "{out}"
    );
    assert!(
        out.contains("<div class=\"fp-cell fp-style-card\">"),
        "{out}"
    );
    assert!(out.contains("<div class=\"fp-cell\">"), "{out}");

    let out = html(vec![image(Some("rounded"))]);
    assert!(
        out.starts_with("<figure class=\"fp-image fp-style-rounded\">"),
        "{out}"
    );

    let gallery = styled(
        BlockKind::Gallery {
            columns: None,
            enlarge: false,
        },
        Some("tiles"),
        vec![image(None)],
    );
    let out = html(vec![gallery]);
    assert!(
        out.starts_with("<figure class=\"fp-gallery fp-style-tiles\">"),
        "{out}"
    );

    let button = styled(
        BlockKind::Button {
            label: "Go".to_owned(),
            href: "/go".to_owned(),
            align: Some("center".to_owned()),
            new_window: false,
        },
        Some("outline"),
        vec![],
    );
    let out = html(vec![button]);
    assert!(
        out.starts_with("<div class=\"fp-button-wrap fp-button-center fp-style-outline\">"),
        "{out}"
    );
}

#[test]
fn a_style_the_renderer_cant_trust_renders_nothing() {
    // Each refused on save; a hand-stored tree renders as if unstyled.
    for bad in ["x\" onclick=\"y", "Card", "a b", ""] {
        let out = html(vec![image(Some(bad))]);
        assert!(
            out.starts_with("<figure class=\"fp-image\">"),
            "{bad:?}: {out}"
        );
    }
    // A kind that takes no style.
    let mut p = para("Plain");
    p.style = Some("card".to_owned());
    assert_eq!(html(vec![p]), "<p>Plain</p>");
}
