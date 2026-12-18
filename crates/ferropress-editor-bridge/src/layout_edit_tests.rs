//! The layout and spacer cards' edits: each keeps what a save keeps and refuses,
//! visibly, what a save would refuse.

use ferropress_core::block::{Block, BlockKind, BlockTree, InlineRun};
use ferropress_core::{LAYOUT_CELLS_RANGE, LAYOUT_DEPTH_MAX};

use crate::layout_edit::{
    Breakpoint, LayoutEdit, Preset, cell_content, edit_layout, edit_spacer, fits_in_cell,
    layout_depth, layout_of, parse_size, spacer,
};

fn para(text: &str) -> Block {
    crate::from_doc::new_block(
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
        Vec::new(),
    )
}

fn uids(layout: &Block) -> Vec<String> {
    layout.children.iter().map(|c| c.uid.clone()).collect()
}

fn sizes(layout: &Block) -> Vec<Option<String>> {
    layout
        .children
        .iter()
        .map(|c| match &c.kind {
            BlockKind::Cell { size, .. } => size.clone(),
            _ => panic!("not a cell"),
        })
        .collect()
}

fn valid(block: &Block) {
    BlockTree::from_blocks(vec![block.clone()])
        .validate()
        .expect("a save keeps it");
}

#[test]
fn every_preset_is_a_layout_a_save_keeps() {
    for preset in Preset::ALL {
        let layout = layout_of(preset);
        valid(&layout);
        assert_eq!(layout.children.len(), preset.sizes().len());
        assert!(layout.children.iter().all(|c| c.children.is_empty()));
    }
    assert_eq!(
        sizes(&layout_of(Preset::ThirdTwoThirds)),
        [None, Some("2fr".to_owned())]
    );
    assert_eq!(
        sizes(&layout_of(Preset::TwoThirdsThird)),
        [Some("2fr".to_owned()), None]
    );
}

#[test]
fn cells_are_added_after_one_or_at_the_end_up_to_the_most_a_layout_holds() {
    let layout = layout_of(Preset::Halves);
    let [a, b] = <[String; 2]>::try_from(uids(&layout)).unwrap();
    let after_a = edit_layout(
        &layout,
        LayoutEdit::AddCell {
            after: Some(a.clone()),
        },
    )
    .unwrap();
    let ids = uids(&after_a);
    assert_eq!(ids.len(), 3);
    assert_eq!((&ids[0], &ids[2]), (&a, &b));
    let at_end = edit_layout(&layout, LayoutEdit::AddCell { after: None }).unwrap();
    assert_eq!(&uids(&at_end)[..2], &[a, b]);
    valid(&at_end);

    let mut full = layout;
    while full.children.len() < *LAYOUT_CELLS_RANGE.end() {
        full = edit_layout(&full, LayoutEdit::AddCell { after: None }).unwrap();
    }
    valid(&full);
    let err = edit_layout(&full, LayoutEdit::AddCell { after: None }).unwrap_err();
    assert!(err.contains("at most 12"), "{err}");
}

#[test]
fn a_cell_is_removed_with_its_content_but_the_last_one_stays() {
    let layout = layout_of(Preset::Halves);
    let [a, b] = <[String; 2]>::try_from(uids(&layout)).unwrap();
    let layout = edit_layout(
        &layout,
        LayoutEdit::CellContent {
            uid: a.clone(),
            depth: 1,
            blocks: vec![para("x")],
        },
    )
    .unwrap();
    let one = edit_layout(&layout, LayoutEdit::RemoveCell(a)).unwrap();
    assert_eq!(uids(&one), std::slice::from_ref(&b));
    let err = edit_layout(&one, LayoutEdit::RemoveCell(b)).unwrap_err();
    assert!(err.contains("at least one cell"), "{err}");
    let gone = edit_layout(&one, LayoutEdit::RemoveCell("nope".into())).unwrap_err();
    assert!(gone.contains("no longer"), "{gone}");
}

#[test]
fn a_cell_moves_with_its_size_and_content_but_not_past_either_end() {
    let layout = layout_of(Preset::ThirdTwoThirds);
    let [a, b] = <[String; 2]>::try_from(uids(&layout)).unwrap();
    let layout = edit_layout(
        &layout,
        LayoutEdit::CellContent {
            uid: b.clone(),
            depth: 1,
            blocks: vec![para("y")],
        },
    )
    .unwrap();
    let moved = edit_layout(&layout, LayoutEdit::MoveCell(b.clone(), -1)).unwrap();
    assert_eq!(uids(&moved), [b.clone(), a.clone()]);
    assert_eq!(sizes(&moved), [Some("2fr".to_owned()), None]);
    assert_eq!(moved.children[0].children.len(), 1);
    assert!(edit_layout(&moved, LayoutEdit::MoveCell(b.clone(), -1)).is_err());
    assert!(edit_layout(&moved, LayoutEdit::MoveCell(a.clone(), 1)).is_err());
    let back = edit_layout(&moved, LayoutEdit::MoveCell(b.clone(), 1)).unwrap();
    assert_eq!(uids(&back), [a, b]);
}

#[test]
fn a_cell_size_is_kept_normalised_per_breakpoint_and_bad_ones_are_refused() {
    let layout = layout_of(Preset::Halves);
    let a = uids(&layout)[0].clone();
    let set = |l: &Block, at, text: &str| {
        edit_layout(l, LayoutEdit::CellSize(a.clone(), at, text.to_owned()))
    };
    let l = set(&layout, Breakpoint::Wide, " 33.330% ").unwrap();
    let l = set(&l, Breakpoint::Medium, "auto").unwrap();
    let l = set(&l, Breakpoint::Narrow, "240px").unwrap();
    valid(&l);
    let BlockKind::Cell {
        size,
        size_medium,
        size_narrow,
        ..
    } = &l.children[0].kind
    else {
        panic!()
    };
    assert_eq!(size.as_deref(), Some("33.33%"));
    assert_eq!(size_medium.as_deref(), Some("auto"));
    assert_eq!(size_narrow.as_deref(), Some("240px"));
    // Empty clears it.
    let cleared = set(&l, Breakpoint::Wide, "").unwrap();
    assert_eq!(sizes(&cleared)[0], None);
    for bad in ["0", "wide", "120vh", "101%", "calc(1px)", "2 fr", "-1fr"] {
        let err = set(&l, Breakpoint::Wide, bad).unwrap_err();
        assert!(err.starts_with("The size can't be"), "{bad}: {err}");
    }
}

#[test]
fn alignment_and_layout_options_take_only_their_lists() {
    let layout = layout_of(Preset::Halves);
    let a = uids(&layout)[0].clone();
    let l = edit_layout(
        &layout,
        LayoutEdit::CellAlign(a.clone(), Some("end".into())),
    )
    .unwrap();
    let l = edit_layout(&l, LayoutEdit::Justify(Some("space-between".into()))).unwrap();
    let l = edit_layout(&l, LayoutEdit::Align(Some("center".into()))).unwrap();
    let l = edit_layout(&l, LayoutEdit::Wrap(true)).unwrap();
    let l = edit_layout(&l, LayoutEdit::Stack("medium".into())).unwrap();
    let l = edit_layout(&l, LayoutEdit::Width(Some("wide".into()))).unwrap();
    let l = edit_layout(&l, LayoutEdit::Gap("0".into())).unwrap();
    let l = edit_layout(&l, LayoutEdit::RowGap("1.5rem".into())).unwrap();
    valid(&l);
    let BlockKind::Layout {
        gap,
        row_gap,
        justify,
        align,
        wrap,
        stack,
        width,
    } = &l.kind
    else {
        panic!()
    };
    assert_eq!(gap.as_deref(), Some("0px"));
    assert_eq!(row_gap.as_deref(), Some("1.5rem"));
    assert_eq!(justify.as_deref(), Some("space-between"));
    assert_eq!(align.as_deref(), Some("center"));
    assert!(*wrap);
    assert_eq!(stack.as_deref(), Some("medium"));
    assert_eq!(width.as_deref(), Some("wide"));
    let column = edit_layout(&l, LayoutEdit::Width(Some(String::new()))).unwrap();
    assert!(matches!(column.kind, BlockKind::Layout { width: None, .. }));
    assert!(edit_layout(&l, LayoutEdit::Width(Some("huge".into()))).is_err());
    // The default stacking is kept as unset; `None` and "" clear a choice.
    let narrow = edit_layout(&l, LayoutEdit::Stack("narrow".into())).unwrap();
    assert!(matches!(narrow.kind, BlockKind::Layout { stack: None, .. }));
    let cleared = edit_layout(&l, LayoutEdit::Justify(Some(String::new()))).unwrap();
    assert!(matches!(
        cleared.kind,
        BlockKind::Layout { justify: None, .. }
    ));

    for bad in [
        LayoutEdit::CellAlign(a, Some("middle".into())),
        LayoutEdit::Justify(Some("left".into())),
        LayoutEdit::Align(Some("baseline".into())),
        LayoutEdit::Stack("wide".into()),
        LayoutEdit::Gap("auto".into()),
        LayoutEdit::RowGap("51%".into()),
    ] {
        assert!(edit_layout(&l, bad.clone()).is_err(), "{bad:?}");
    }
}

#[test]
fn a_cell_takes_any_valid_blocks_but_no_cell() {
    let layout = layout_of(Preset::Halves);
    let a = uids(&layout)[0].clone();
    let inner = layout_of(Preset::Thirds);
    let l = edit_layout(
        &layout,
        LayoutEdit::CellContent {
            uid: a.clone(),
            depth: 1,
            blocks: vec![para("h"), inner.clone()],
        },
    )
    .unwrap();
    valid(&l);
    assert_eq!(l.children[0].children.len(), 2);
    let cell = inner.children[0].clone();
    let err = edit_layout(
        &l,
        LayoutEdit::CellContent {
            uid: a.clone(),
            depth: 1,
            blocks: vec![cell],
        },
    )
    .unwrap_err();
    assert!(err.contains("cell of its own"), "{err}");
    let mut bad = layout_of(Preset::Halves);
    bad.children.clear();
    let err = edit_layout(
        &l,
        LayoutEdit::CellContent {
            uid: a,
            depth: 1,
            blocks: vec![bad],
        },
    )
    .unwrap_err();
    assert!(err.contains("can't be kept"), "{err}");
}

#[test]
fn a_cells_content_may_nest_layouts_only_as_deep_as_the_limit() {
    let layout = layout_of(Preset::Halves);
    let a = uids(&layout)[0].clone();
    let inner = vec![layout_of(Preset::Thirds)];
    let at = |depth| LayoutEdit::CellContent {
        uid: a.clone(),
        blocks: inner.clone(),
        depth,
    };
    assert!(edit_layout(&layout, at(LAYOUT_DEPTH_MAX - 1)).is_ok());
    let err = edit_layout(&layout, at(LAYOUT_DEPTH_MAX)).unwrap_err();
    assert!(err.contains("at most"), "{err}");
}

#[test]
fn depth_counts_nested_layouts_and_bounds_what_a_cell_may_hold() {
    assert_eq!(layout_depth(&[para("p")]), 0);
    let mut nested = layout_of(Preset::Halves);
    assert_eq!(layout_depth(std::slice::from_ref(&nested)), 1);
    for _ in 1..LAYOUT_DEPTH_MAX {
        let mut outer = layout_of(Preset::Halves);
        outer.children[0].children.push(nested);
        nested = outer;
    }
    assert_eq!(
        layout_depth(std::slice::from_ref(&nested)),
        LAYOUT_DEPTH_MAX
    );
    valid(&nested);
    let one = vec![layout_of(Preset::Halves)];
    assert!(fits_in_cell(LAYOUT_DEPTH_MAX - 1, &one).is_ok());
    assert!(fits_in_cell(LAYOUT_DEPTH_MAX, &one).is_err());
    assert!(fits_in_cell(LAYOUT_DEPTH_MAX, &[para("p")]).is_ok());
}

#[test]
fn an_empty_cell_editor_gives_an_empty_cell() {
    assert!(cell_content(vec![para("")]).is_empty());
    assert_eq!(cell_content(vec![para("x")]).len(), 1);
    assert_eq!(cell_content(vec![para(""), para("")]).len(), 2);
}

#[test]
fn a_spacer_takes_a_height_and_nothing_else() {
    let s = spacer();
    valid(&s);
    let tall = edit_spacer(&s, "40px").unwrap();
    assert!(matches!(&tall.kind, BlockKind::Spacer { height } if height == "40px"));
    assert_eq!(tall.uid, s.uid);
    for bad in ["", "auto", "0", "10fr", "50%", "101vh"] {
        assert!(edit_spacer(&s, bad).is_err(), "{bad}");
    }
    assert!(edit_spacer(&layout_of(Preset::Halves), "1rem").is_err());
    assert!(edit_layout(&s, LayoutEdit::Wrap(true)).is_err());
    assert_eq!(
        parse_size(ferropress_core::SizeUse::Height, "height", " 2.50rem ").unwrap(),
        Some("2.5rem".to_owned())
    );
}

#[test]
fn a_layout_and_its_cells_wear_styles_by_name() {
    let layout = layout_of(Preset::Halves);
    let a = uids(&layout)[0].clone();
    let l = edit_layout(
        &layout,
        LayoutEdit::CellStyle(a.clone(), Some("card".into())),
    )
    .unwrap();
    let l = edit_layout(&l, LayoutEdit::Style(Some("band".into()))).unwrap();
    valid(&l);
    assert_eq!(l.style.as_deref(), Some("band"));
    assert_eq!(l.children[0].style.as_deref(), Some("card"));
    assert_eq!(l.children[1].style, None);
    // Each clears; a bad name or an unknown cell is refused.
    let cleared = edit_layout(&l, LayoutEdit::CellStyle(a.clone(), None)).unwrap();
    assert_eq!(cleared.children[0].style, None);
    assert!(edit_layout(&l, LayoutEdit::Style(Some("Band!".into()))).is_err());
    assert!(
        edit_layout(
            &l,
            LayoutEdit::CellStyle("nope".into(), Some("card".into()))
        )
        .is_err()
    );
}
