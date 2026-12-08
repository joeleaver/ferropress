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
//! marker line counts as left over only when the file holds more lines of that marker than
//! either side of the conflict does. Lines of one marker are identical, so when there are
//! too many, every line of that marker is listed (a person can't be told which one the
//! side had of its own); deleting the extra ones clears them all. The admin's merge editor
//! and the server's draft write both use [`markers_left`], so the two never disagree.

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
/// conflict had sides `ours` and `theirs`, still holds (module docs): every line of a
/// marker that `text` has more of than the side holding more of it. Empty when the file
/// may be saved.
pub fn markers_left(text: &str, ours: &str, theirs: &str) -> Vec<usize> {
    let count = |t: &str, marker: &str| bare_lines(t).iter().filter(|l| **l == marker).count();
    let over: Vec<&str> = MARKERS
        .into_iter()
        .filter(|m| count(text, m) > count(ours, m).max(count(theirs, m)))
        .collect();
    bare_lines(text)
        .iter()
        .enumerate()
        .filter(|(_, l)| over.contains(l))
        .map(|(i, _)| i + 1)
        .collect()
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
        assert_eq!(
            markers_left("Title\n=======\n=======\n", ours, theirs),
            [2, 3]
        );
    }

    #[test]
    fn marker_lines_the_file_really_holds_do_not_count() {
        // A template that documents git conflicts holds all three lines on both sides.
        let doc = "<pre>\n<<<<<<< ours\nmine\n=======\nyours\n>>>>>>> theirs\n</pre>\n";
        let ours = format!("{doc}<p>ours</p>\n");
        let theirs = format!("{doc}<p>theirs</p>\n");
        let settled = format!("{doc}<p>both</p>\n");
        assert_eq!(markers_left(&settled, &ours, &theirs), Vec::<usize>::new());
        // With the clash still in it, each marker is one too many.
        let unsettled =
            format!("{doc}<<<<<<< ours\n<p>ours</p>\n=======\n<p>theirs</p>\n>>>>>>> theirs\n");
        assert_eq!(
            markers_left(&unsettled, &ours, &theirs),
            [2, 4, 6, 8, 10, 12]
        );
        // One side alone having the lines is enough: the file may keep them.
        assert_eq!(markers_left(&settled, &ours, "b\n"), Vec::<usize>::new());
    }
}
