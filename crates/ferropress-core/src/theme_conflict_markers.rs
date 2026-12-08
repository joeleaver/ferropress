//! The conflict markers of a theme file's proposed merge (`docs/design/theme-editing.md`,
//! section 3.4, step 4), and the one rule for when a written version of a conflicted file
//! still holds them.
//!
//! The server's line merge marks a clash git-style, each marker a line of its own:
//! [`OURS_MARKER`], our lines, [`SEPARATOR`], their lines, [`THEIRS_MARKER`]. A person (in
//! the admin) or an agent (over MCP) settles the clash by writing the file without them.
//!
//! A theme file may hold such lines legitimately, though: a Markdown heading rule is a
//! bare `=======`, and a template that documents git conflicts may show all three. So a
//! marker line in the written file is left over unless it is **a side's own line, in the
//! side's own place**: the written file is aligned with each side by its other lines (the
//! longest run of them the two have in common, in order), and a marker line counts as the
//! side's when, between the same two aligned lines, the side holds that marker line too
//! (matched in order with the other marker lines there). Counting alone could not tell a
//! side's rule from the merge's separator: with a side's own `=======` deleted and the
//! merge's kept, the count is right but the line left is the merge's, between lines the side
//! never put it between. The admin's merge editor and the server's draft write both use
//! [`markers_left`], so the two never disagree.

use similar::{Algorithm, DiffOp, capture_diff_slices};

/// The label after `<<<<<<<`.
pub const OURS_LABEL: &str = "ours";
/// The label after `>>>>>>>`.
pub const THEIRS_LABEL: &str = "theirs";
/// The marker opening a clash, then our lines.
pub const OURS_MARKER: &str = "<<<<<<< ours";
/// The marker between our lines and theirs.
pub const SEPARATOR: &str = "=======";
/// The marker closing a clash, after their lines.
pub const THEIRS_MARKER: &str = ">>>>>>> theirs";

/// The three markers, in the order a clash has them.
const MARKERS: [&str; 3] = [OURS_MARKER, SEPARATOR, THEIRS_MARKER];

/// A line's text without its ending (`\n` or `\r\n`).
pub fn bare(line: &str) -> &str {
    let line = line.strip_suffix('\n').unwrap_or(line);
    line.strip_suffix('\r').unwrap_or(line)
}

/// The lines of `text`, each without its ending.
pub fn bare_lines(text: &str) -> Vec<&str> {
    text.split_inclusive('\n').map(bare).collect()
}

/// Whether `text` has any marker line at all: a cheap test before the sides are read.
pub fn has_marker_lines(text: &str) -> bool {
    bare_lines(text).iter().any(|l| MARKERS.contains(l))
}

/// The numbers (from 1) of the marker lines `text`, a written version of a file whose
/// conflict had sides `ours` and `theirs`, still holds (module docs): every marker line that
/// is neither side's own line in that side's place. Empty when the file may be saved.
pub fn markers_left(text: &str, ours: &str, theirs: &str) -> Vec<usize> {
    let lines = bare_lines(text);
    if !lines.iter().any(|l| is_marker(l)) {
        return Vec::new();
    }
    let of_ours = sides_own(&lines, &bare_lines(ours));
    let of_theirs = sides_own(&lines, &bare_lines(theirs));
    (0..lines.len())
        .filter(|&i| is_marker(lines[i]) && !of_ours[i] && !of_theirs[i])
        .map(|i| i + 1)
        .collect()
}

/// Whether `line` is one of the three markers.
fn is_marker(line: &str) -> bool {
    MARKERS.contains(&line)
}

/// A line as the alignment compares it: an ordinary line by its text; a marker line never
/// equal to anything, so the alignment is made by the other lines alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Key<'a> {
    Line(&'a str),
    TextMarker(usize),
    SideMarker(usize),
}

/// `lines` as the alignment compares them, a marker line at `i` as `marker(i)`.
fn keys<'a>(lines: &[&'a str], marker: fn(usize) -> Key<'a>) -> Vec<Key<'a>> {
    lines
        .iter()
        .enumerate()
        .map(|(i, l)| {
            if is_marker(l) {
                marker(i)
            } else {
                Key::Line(l)
            }
        })
        .collect()
}

/// For each line of `text`, whether it is a marker line `side` has of its own, in its own
/// place (module docs).
fn sides_own(text: &[&str], side: &[&str]) -> Vec<bool> {
    let text_keys = keys(text, Key::TextMarker);
    let side_keys = keys(side, Key::SideMarker);
    let mut own = vec![false; text.len()];
    // The gaps between aligned ordinary lines, as `(text range, side range)`.
    let mut gap_start = (0, 0);
    let mut gaps = Vec::new();
    for op in capture_diff_slices(Algorithm::Myers, &text_keys, &side_keys) {
        if let DiffOp::Equal {
            old_index,
            new_index,
            len,
        } = op
        {
            gaps.push((gap_start.0..old_index, gap_start.1..new_index));
            gap_start = (old_index + len, new_index + len);
        }
    }
    gaps.push((gap_start.0..text.len(), gap_start.1..side.len()));
    for (text_gap, side_gap) in gaps {
        let text_markers: Vec<usize> = text_gap.filter(|&i| is_marker(text[i])).collect();
        let side_markers: Vec<&str> = side_gap.map(|j| side[j]).filter(|l| is_marker(l)).collect();
        if text_markers.is_empty() || side_markers.is_empty() {
            continue;
        }
        let gap_text: Vec<&str> = text_markers.iter().map(|&i| text[i]).collect();
        for op in capture_diff_slices(Algorithm::Myers, &gap_text, &side_markers) {
            if let DiffOp::Equal { old_index, len, .. } = op {
                for &i in &text_markers[old_index..old_index + len] {
                    own[i] = true;
                }
            }
        }
    }
    own
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_markers_are_their_labels() {
        assert_eq!(OURS_MARKER, format!("<<<<<<< {OURS_LABEL}"));
        assert_eq!(THEIRS_MARKER, format!(">>>>>>> {THEIRS_LABEL}"));
    }

    #[test]
    fn a_clashs_markers_are_found_by_line() {
        let (ours, theirs) = ("a\n", "b\n");
        let text = "<<<<<<< ours\na\n=======\nb\n>>>>>>> theirs\n";
        assert_eq!(markers_left(text, ours, theirs), [1, 3, 5]);
        assert!(has_marker_lines(text));
        // Both lines kept, the markers deleted.
        assert_eq!(markers_left("a\nb\n", ours, theirs), Vec::<usize>::new());
        assert!(!has_marker_lines("a\nb\n"));
        // An opening marker with no newline after it still counts, and so does one
        // ending in CRLF.
        assert_eq!(markers_left("x\n<<<<<<< ours", "x\n", theirs), [2]);
        assert_eq!(markers_left("x\r\n>>>>>>> theirs\r\n", "x\n", theirs), [2]);
    }

    #[test]
    fn a_separator_a_side_has_of_its_own_does_not_count() {
        let (ours, theirs) = ("Title\n=======\n", "b\n");
        assert_eq!(
            markers_left("Title\n=======\nmore\n", ours, theirs),
            Vec::<usize>::new()
        );
        // Two rules where the side has one: the second, past the side's own, is left.
        assert_eq!(markers_left("Title\n=======\n=======\n", ours, theirs), [3]);
    }

    #[test]
    fn the_merges_separator_left_where_a_sides_own_was_deleted_counts() {
        // Ours has a rule of its own inside the clash; the proposal is
        // `<<<<<<< ours / A / ======= / B / ======= / C / >>>>>>> theirs`.
        let (ours, theirs) = ("A\n=======\nB\n", "C\n");
        // Ours' own rule deleted, the merge's separator kept: the count is right, but the
        // rule left sits between B and C, where no side has one.
        assert_eq!(markers_left("A\nB\n=======\nC\n", ours, theirs), [3]);
        // The merge's separator deleted, ours' rule kept in its place: settled.
        assert_eq!(
            markers_left("A\n=======\nB\nC\n", ours, theirs),
            Vec::<usize>::new()
        );
        // The same with the rule outside the clash, at the top of the file.
        let (ours, theirs) = ("=======\nhead\nX\n", "=======\nhead\nY\n");
        assert_eq!(markers_left("head\nX\n=======\nY\n", ours, theirs), [3]);
        assert_eq!(
            markers_left("=======\nhead\nX\nY\n", ours, theirs),
            Vec::<usize>::new()
        );
    }

    #[test]
    fn a_marker_line_no_side_has_counts() {
        assert_eq!(markers_left("a\n=======\nb\n", "a\n", "b\n"), [2]);
    }

    #[test]
    fn marker_lines_the_file_really_holds_do_not_count() {
        // A template that documents git conflicts holds all three lines on both sides.
        let doc = "<pre>\n<<<<<<< ours\nmine\n=======\nyours\n>>>>>>> theirs\n</pre>\n";
        let ours = format!("{doc}<p>ours</p>\n");
        let theirs = format!("{doc}<p>theirs</p>\n");
        let settled = format!("{doc}<p>both</p>\n");
        assert_eq!(markers_left(&settled, &ours, &theirs), Vec::<usize>::new());
        // With the clash still in it, only the clash's own markers are left.
        let unsettled =
            format!("{doc}<<<<<<< ours\n<p>ours</p>\n=======\n<p>theirs</p>\n>>>>>>> theirs\n");
        assert_eq!(markers_left(&unsettled, &ours, &theirs), [8, 10, 12]);
        // One side alone having the lines is enough: the file may keep them.
        assert_eq!(markers_left(&settled, &ours, "b\n"), Vec::<usize>::new());
    }
}
