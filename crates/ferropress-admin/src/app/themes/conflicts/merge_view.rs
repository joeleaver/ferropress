//! The proposed merge's pure rules (mockup `conflicts-merge.html`): how each line
//! of the server's line merge is set, and which marker lines an edited merge still
//! holds.
//!
//! The server marks a clash git-style, each marker a line of its own:
//! `<<<<<<< ours`, our lines, `=======`, their lines, `>>>>>>> theirs`. Between the
//! markers our lines take ours' ink and theirs theirs'; outside them, a line ours
//! doesn't have is one the merge brought in from theirs. Lines compare with their
//! endings dropped, as the panes show them.

use similar::{Algorithm, DiffOp, capture_diff_slices};

use super::super::three_way::{self, Piece};

/// The marker opening a clash, then our lines.
pub(super) const OURS_MARKER: &str = "<<<<<<< ours";
/// The marker between our lines and theirs.
pub(super) const SEPARATOR: &str = "=======";
/// The marker closing a clash, after their lines.
pub(super) const THEIRS_MARKER: &str = ">>>>>>> theirs";

/// How one line of the merge is set.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    /// As ours has it.
    Plain,
    /// Brought in from theirs by the merge.
    Brought,
    /// Our side of a clash.
    Ours,
    /// Their side of a clash.
    Theirs,
    /// A conflict marker.
    Marker,
}

/// One line of the merge: its number (from 1), its text without the ending, and
/// how it is set.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct MergeLine {
    pub(super) num: usize,
    pub(super) text: String,
    pub(super) kind: Kind,
}

/// A line's text without its ending.
fn bare(line: &str) -> &str {
    let line = line.strip_suffix('\n').unwrap_or(line);
    line.strip_suffix('\r').unwrap_or(line)
}

/// The lines of `text`, each without its ending.
fn bare_lines(text: &str) -> Vec<&str> {
    text.split_inclusive('\n').map(bare).collect()
}

/// Each line of `merged` set against `ours` (module docs).
pub(super) fn lines(merged: &str, ours: &str) -> Vec<MergeLine> {
    let merged_lines = bare_lines(merged);
    let ours_lines = bare_lines(ours);
    let mut kept = vec![false; merged_lines.len()];
    for op in capture_diff_slices(Algorithm::Myers, &ours_lines, &merged_lines) {
        if let DiffOp::Equal { new_index, len, .. } = op {
            kept[new_index..new_index + len].fill(true);
        }
    }
    #[derive(PartialEq)]
    enum In {
        Outside,
        OursSide,
        TheirsSide,
    }
    let mut at = In::Outside;
    merged_lines
        .iter()
        .enumerate()
        .map(|(i, text)| {
            let kind = match (&at, *text) {
                (In::Outside, OURS_MARKER) => {
                    at = In::OursSide;
                    Kind::Marker
                }
                (In::OursSide, SEPARATOR) => {
                    at = In::TheirsSide;
                    Kind::Marker
                }
                (In::TheirsSide, THEIRS_MARKER) => {
                    at = In::Outside;
                    Kind::Marker
                }
                (In::OursSide, _) => Kind::Ours,
                (In::TheirsSide, _) => Kind::Theirs,
                (In::Outside, _) if kept[i] => Kind::Plain,
                (In::Outside, _) => Kind::Brought,
            };
            MergeLine {
                num: i + 1,
                text: (*text).to_owned(),
                kind,
            }
        })
        .collect()
}

/// The merge as shown: long runs of lines as ours has them fold, as the panes'
/// unchanged runs do.
pub(super) fn pieces(merged: &str, ours: &str) -> Vec<Piece<MergeLine>> {
    three_way::fold_by(lines(merged, ours), |l| l.kind == Kind::Plain)
}

/// The numbers (from 1) of the marker lines `text` still holds. An opening or
/// closing marker always counts. A bare `=======` line counts only when there are
/// more of them than either side has of its own (a Markdown heading rule, say), so
/// a file that holds one legitimately can still be saved once the clashes are gone.
pub(super) fn markers_left(text: &str, ours: &str, theirs: &str) -> Vec<usize> {
    let count = |t: &str| bare_lines(t).iter().filter(|l| **l == SEPARATOR).count();
    let separators_allowed = count(ours).max(count(theirs));
    let separators_counted = count(text) > separators_allowed;
    bare_lines(text)
        .iter()
        .enumerate()
        .filter(|(_, l)| {
            **l == OURS_MARKER || **l == THEIRS_MARKER || (separators_counted && **l == SEPARATOR)
        })
        .map(|(i, _)| i + 1)
        .collect()
}

/// The offset at which line `num` (from 1) of `text` starts, in UTF-16 units as a
/// text field's selection counts them, for putting the caret there; the end of the
/// text past its last line.
pub(super) fn line_start(text: &str, num: usize) -> usize {
    text.split_inclusive('\n')
        .take(num.saturating_sub(1))
        .map(|l| l.encode_utf16().count())
        .sum()
}

/// `text` with its line endings made CRLF when `like` (the proposal) uses CRLF: a
/// text area hands back LF line breaks whatever the file had, and a merge keeps the
/// file's own endings. LF text is returned as it is.
pub(super) fn with_line_endings(text: &str, like: &str) -> String {
    if like.contains("\r\n") {
        text.replace("\r\n", "\n").replace('\n', "\r\n")
    } else {
        text.to_owned()
    }
}

/// "1 conflict to settle by hand.", "2 conflicts to settle by hand."
pub(super) fn conflicts_left_text(n: usize) -> String {
    if n == 1 {
        "1 conflict to settle by hand.".to_owned()
    } else {
        format!("{n} conflicts to settle by hand.")
    }
}

#[cfg(test)]
#[path = "merge_view_tests.rs"]
mod tests;
