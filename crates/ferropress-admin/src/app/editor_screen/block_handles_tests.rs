//! The block handle's geometry and keys (`block_handles`).

use super::*;

fn line(top: f32) -> Option<Line> {
    Some(Line { top, height: 20.0 })
}

#[test]
fn the_pointer_shows_the_block_whose_first_line_is_above_it() {
    let lines = [line(0.0), line(40.0), line(100.0)];
    assert_eq!(hovered_block(&lines, 160.0, 5.0), Some(0));
    assert_eq!(hovered_block(&lines, 160.0, 40.0), Some(1));
    assert_eq!(hovered_block(&lines, 160.0, 99.0), Some(1));
    assert_eq!(hovered_block(&lines, 160.0, 150.0), Some(2));
    // Just above the first block still counts as beside it.
    assert_eq!(hovered_block(&lines, 160.0, -SLACK + 1.0), Some(0));
}

#[test]
fn a_pointer_clear_of_the_blocks_shows_none() {
    let lines = [line(0.0), line(40.0)];
    assert_eq!(hovered_block(&lines, 80.0, -SLACK - 1.0), None);
    assert_eq!(hovered_block(&lines, 80.0, 80.0 + SLACK + 1.0), None);
    assert_eq!(hovered_block(&[], 80.0, 10.0), None);
    assert_eq!(hovered_block(&[None, None], 80.0, 10.0), None);
}

#[test]
fn a_block_without_geometry_is_skipped() {
    let lines = [line(0.0), None, line(100.0)];
    assert_eq!(hovered_block(&lines, 160.0, 60.0), Some(0));
}

#[test]
fn a_drop_lands_at_the_nearest_boundary() {
    let lines = [line(0.0), line(40.0), line(100.0)];
    assert_eq!(nearest_boundary(&lines, 160.0, 15.0), Some((0, 0.0)));
    assert_eq!(nearest_boundary(&lines, 160.0, 25.0), Some((1, 40.0)));
    assert_eq!(nearest_boundary(&lines, 160.0, 90.0), Some((2, 100.0)));
    // Past the middle of the last block: the end of the document.
    assert_eq!(nearest_boundary(&lines, 160.0, 140.0), Some((3, 160.0)));
    assert_eq!(nearest_boundary(&[], 160.0, 10.0), None);
}

fn key(name: &str, alt: bool, shift: bool, primary: bool) -> EditorKey<'_> {
    EditorKey {
        key: name,
        primary,
        ctrl: primary,
        meta: false,
        shift,
        alt,
        repeat: false,
    }
}

#[test]
fn the_dragged_block_is_picked_among_the_blocks_only() {
    assert_eq!(
        dragged_rule(MAIN_SHEET, 0),
        ".ed__work > .sheet [data-pm-editor] > :nth-child(1 of [data-pm-type]) { opacity: .45; }"
    );
    assert!(
        dragged_rule("#fp-celled-1 .sheet", 4)
            .starts_with("#fp-celled-1 .sheet [data-pm-editor] > :nth-child(5 of [data-pm-type])")
    );
}

#[test]
fn alt_shift_arrows_nudge_and_nothing_else_does() {
    assert_eq!(nudge_key(&key("ArrowUp", true, true, false)), Some(true));
    assert_eq!(nudge_key(&key("ArrowDown", true, true, false)), Some(false));
    assert_eq!(nudge_key(&key("ArrowUp", true, false, false)), None);
    assert_eq!(nudge_key(&key("ArrowUp", false, true, false)), None);
    assert_eq!(nudge_key(&key("ArrowUp", true, true, true)), None);
    assert_eq!(nudge_key(&key("ArrowLeft", true, true, false)), None);
}
