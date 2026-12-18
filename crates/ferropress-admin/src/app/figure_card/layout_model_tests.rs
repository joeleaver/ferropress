//! The layout card's view-model: what it reads off a layout and how it draws it.

use ferropress_core::block::{Block, BlockKind, InlineRun, SizeUse};
use ferropress_editor_bridge::figure_edit::image_from_media_url;
use ferropress_editor_bridge::layout_edit::{
    Breakpoint, LayoutEdit, Preset, edit_layout, layout_of, spacer,
};

use super::*;

fn text_block(kind: BlockKind, text: &str) -> Block {
    let mut kind = kind;
    if let BlockKind::Paragraph { runs, .. } | BlockKind::Heading { runs, .. } = &mut kind {
        runs.push(InlineRun {
            text: text.to_owned(),
            marks: Vec::new(),
            href: None,
            new_window: false,
            color: None,
        });
    }
    Block {
        uid: format!("b-{text}"),
        kind,
        children: Vec::new(),
        style: None,
    }
}

fn para(text: &str) -> Block {
    text_block(
        BlockKind::Paragraph {
            runs: Vec::new(),
            align: None,
            font_size: None,
        },
        text,
    )
}

fn heading(text: &str) -> Block {
    text_block(
        BlockKind::Heading {
            level: 2,
            runs: Vec::new(),
            align: None,
            font_size: None,
        },
        text,
    )
}

#[test]
fn a_layout_reads_as_its_options_and_cells() {
    let layout = layout_of(Preset::ThirdTwoThirds);
    let view = layout_view(&layout).expect("a layout");
    assert_eq!(view.stack, "narrow", "unset is the default");
    assert_eq!((view.gap.as_str(), view.justify.as_str()), ("", ""));
    assert_eq!(view.cells.len(), 2);
    assert_eq!(view.cells[0].measure, "1fr");
    assert_eq!(view.cells[0].size, "");
    assert_eq!(view.cells[1].measure, "2fr");
    assert_eq!(view.cells[1].style, "--cell-flex:2 1 0%");
    assert_eq!(summary(&view), "2 cells, stacked on narrow screens");
    assert!(layout_view(&spacer()).is_none());
}

#[test]
fn the_preview_draws_each_size_as_the_page_does() {
    assert_eq!(preview_flex(""), "1 1 0%");
    assert_eq!(preview_flex("auto"), "0 0 auto");
    assert_eq!(preview_flex("1.5fr"), "1.5 1 0%");
    assert_eq!(preview_flex("33.33%"), "0 1 33.33%");
    assert_eq!(preview_flex("240px"), "0 1 240px");
    // A stored string that doesn't parse never reaches the style.
    assert_eq!(preview_flex("1px;color:red"), "1 1 0%");
}

#[test]
fn the_row_takes_the_layouts_gap_spread_and_alignment() {
    let layout = layout_of(Preset::Halves);
    let mut l = edit_layout(&layout, LayoutEdit::Gap("2rem".into())).unwrap();
    l = edit_layout(&l, LayoutEdit::Justify(Some("space-between".into()))).unwrap();
    l = edit_layout(&l, LayoutEdit::Align(Some("end".into()))).unwrap();
    let view = layout_view(&l).unwrap();
    assert_eq!(
        row_style(&view),
        "--ly-gap:2rem;--ly-justify:space-between;--ly-align:flex-end"
    );
    let plain = layout_view(&layout).unwrap();
    assert_eq!(
        row_style(&plain),
        "--ly-gap:1rem;--ly-justify:flex-start;--ly-align:stretch"
    );
    let a = l.children[0].uid.clone();
    let aligned = edit_layout(&l, LayoutEdit::CellAlign(a, Some("center".into()))).unwrap();
    assert_eq!(
        layout_view(&aligned).unwrap().cells[0].style,
        "--cell-flex:1 1 0%;--cell-align:center"
    );
}

#[test]
fn a_cell_is_summed_up_in_a_few_lines() {
    let layout = layout_of(Preset::Halves);
    let a = layout.children[0].uid.clone();
    let image = image_from_media_url("/media/0a1b-2c3d", "A harbour").expect("an image");
    let long = "word ".repeat(40);
    let content = vec![
        heading("Our story"),
        para(&long),
        image,
        layout_of(Preset::Thirds),
        para("left out"),
    ];
    let l = edit_layout(
        &layout,
        LayoutEdit::CellContent {
            uid: a.clone(),
            depth: 1,
            blocks: content,
        },
    )
    .unwrap();
    let view = layout_view(&l).unwrap();
    let cell = &view.cells[0];
    let kinds: Vec<_> = cell.lines.iter().map(|l| l.kind.as_str()).collect();
    assert_eq!(kinds, ["H2", "\u{b6}", "Img"]);
    assert!(cell.lines[0].heading);
    assert_eq!(cell.lines[0].text, "Our story");
    assert!(cell.lines[1].text.ends_with('\u{2026}'));
    assert_eq!(cell.lines[1].text.chars().count(), 80);
    assert_eq!(cell.lines[2].text, "A harbour");
    assert_eq!(cell.more, 2);
    assert!(view.cells[1].lines.is_empty());
}

#[test]
fn cells_are_named_by_place_and_know_their_ends() {
    let layout = layout_of(Preset::Thirds);
    let view = layout_view(&layout).unwrap();
    let ids: Vec<_> = view.cells.iter().map(|c| c.uid.clone()).collect();
    assert_eq!(cell_label(&view, &ids[1]), "Cell 2 of 3");
    assert_eq!(cell_label(&view, "gone"), "");
    assert_eq!(cell_ends(&view, &ids[0]), (true, false));
    assert_eq!(cell_ends(&view, &ids[2]), (false, true));
    let one = layout_of(Preset::Halves);
    let b = one.children[1].uid.clone();
    let one = edit_layout(&one, LayoutEdit::RemoveCell(b)).unwrap();
    let v = layout_view(&one).unwrap();
    assert_eq!(cell_ends(&v, &v.cells[0].uid), (true, true));
    assert_eq!(summary(&v), "1 cell, stacked on narrow screens");
}

#[test]
fn sizes_read_back_per_breakpoint_and_bad_ones_are_named_as_typed() {
    let layout = layout_of(Preset::Halves);
    let a = layout.children[0].uid.clone();
    let l = edit_layout(
        &layout,
        LayoutEdit::CellSize(a, Breakpoint::Medium, "40%".into()),
    )
    .unwrap();
    assert_eq!(layout_view(&l).unwrap().cells[0].size_medium, "40%");
    assert_eq!(size_problem(SizeUse::Track, ""), "");
    assert_eq!(size_problem(SizeUse::Track, " 2fr "), "");
    assert!(!size_problem(SizeUse::Track, "12 col").is_empty());
    assert!(!size_problem(SizeUse::Height, "auto").is_empty());
    // Every quick pick is a size a cell can take.
    for (value, _) in SIZE_PICKS {
        assert_eq!(size_problem(SizeUse::Track, value), "", "{value}");
    }
    for value in HEIGHT_PICKS {
        assert_eq!(size_problem(SizeUse::Height, value), "", "{value}");
    }
}

#[test]
fn the_choices_are_the_ones_a_layout_can_hold() {
    use ferropress_core::{LAYOUT_ALIGN, LAYOUT_JUSTIFY, LAYOUT_STACK, LAYOUT_WIDTHS};
    for (v, _) in JUSTIFY_CHOICES.iter().skip(1) {
        assert!(LAYOUT_JUSTIFY.contains(v), "{v}");
    }
    for (v, _) in ALIGN_CHOICES
        .iter()
        .skip(1)
        .chain(CELL_ALIGN_CHOICES.iter().skip(1))
    {
        assert!(LAYOUT_ALIGN.contains(v), "{v}");
    }
    let stacks: Vec<_> = STACK_CHOICES.iter().map(|(v, _)| *v).collect();
    assert_eq!(stacks, LAYOUT_STACK);
    let widths: Vec<_> = WIDTH_CHOICES.iter().skip(1).map(|(v, _)| *v).collect();
    assert_eq!(widths, LAYOUT_WIDTHS);
}

#[test]
fn a_spacer_reads_as_its_height() {
    let s = spacer();
    assert_eq!(spacer_height(&s).as_deref(), Some("2rem"));
    assert_eq!(spacer_style("40px"), "--sp-h:40px");
    assert_eq!(spacer_style("40px;x"), "--sp-h:2rem");
    assert!(spacer_height(&layout_of(Preset::Halves)).is_none());
}

#[test]
fn a_button_in_a_cell_is_summed_up_by_its_label() {
    let layout = layout_of(Preset::Halves);
    let a = layout.children[0].uid.clone();
    use ferropress_editor_bridge::button_edit::{button, set_button_href, set_button_label};
    let button = set_button_label(&button(), "Book a walk").unwrap();
    let button = set_button_href(&button, "/book").unwrap();
    let l = edit_layout(
        &layout,
        LayoutEdit::CellContent {
            uid: a,
            depth: 1,
            blocks: vec![button],
        },
    )
    .unwrap();
    let view = layout_view(&l).unwrap();
    let line = &view.cells[0].lines[0];
    assert_eq!(line.kind, "\u{25ad}");
    assert_eq!(line.text, "Button, Book a walk");
}
