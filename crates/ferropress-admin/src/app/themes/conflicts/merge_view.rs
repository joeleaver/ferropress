//! The proposed merge's pure rules (mockup `conflicts-merge.html`): how each line
//! of the server's line merge is set. Which marker lines an edited merge still holds
//! is the server's own rule, shared with it
//! (`ferropress_core::theme_conflict_markers::markers_left`), so a merge this screen
//! lets through is one the draft write takes.
//!
//! The server marks a clash git-style, each marker a line of its own:
//! `<<<<<<< ours`, our lines, `=======`, their lines, `>>>>>>> theirs`. Between the
//! markers our lines take ours' ink and theirs theirs'; outside them, a line ours
//! doesn't have is one the merge brought in from theirs. Lines compare with their
//! endings dropped, as the panes show them.

use similar::{Algorithm, DiffOp, capture_diff_slices};

use ferropress_core::theme_conflict_markers::{OURS_MARKER, SEPARATOR, THEIRS_MARKER, bare_lines};

use super::super::three_way::{self, Piece};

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

/// The text "Edit the merge" opens with: the version the draft already holds when the
/// person wrote one for this file (a merge saved earlier, or an edit), so reopening
/// carries on from it rather than throwing it away; otherwise the server's proposal.
pub(super) fn edit_start(proposal: &str, saved_edit: Option<&str>) -> String {
    saved_edit.unwrap_or(proposal).to_owned()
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
