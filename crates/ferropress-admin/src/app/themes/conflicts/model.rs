//! The conflicts screen's pure rules: a file's version on each side, which lines
//! each side changed, the progress steps, and the sentences the screen writes.

use super::super::patch::{self, LineKind};
use crate::api::themes::FileContent;

/// One side's version of a file.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Side {
    Text(String),
    /// The side doesn't have the file.
    Absent,
    /// Not text (an image, a font, or bytes that aren't UTF-8): no line view
    /// here, only its size and hash; its bytes as base64, so choosing it writes
    /// them back.
    Binary {
        size: u64,
        sha256: String,
        base64: String,
    },
}

impl Side {
    /// A side as the routes give it: the file's content, or `None` where the side
    /// lacks the file.
    pub(super) fn of(file: Option<FileContent>) -> Side {
        match file {
            None => Side::Absent,
            Some(f) if f.is_text() => Side::Text(f.content),
            Some(f) => Side::Binary {
                size: f.size,
                sha256: f.sha256,
                base64: f.content,
            },
        }
    }

    /// The text, with an absent file read as empty (for the line views); `None`
    /// for a non-text file.
    pub(super) fn text_or_empty(&self) -> Option<&str> {
        match self {
            Side::Text(t) => Some(t),
            Side::Absent => Some(""),
            Side::Binary { .. } => None,
        }
    }
}

/// The lines a patch changes: removed lines by their old number, added ones
/// by their new number, each once, in order.
pub(super) fn changed_lines(patch_text: &str) -> Vec<usize> {
    let mut lines: Vec<usize> = patch::parse(patch_text)
        .into_iter()
        .filter_map(|line| match line.kind {
            LineKind::Del => line.old,
            LineKind::Add => line.new,
            _ => None,
        })
        .collect();
    lines.sort_unstable();
    lines.dedup();
    lines
}

/// "line 2", "lines 2 and 9".
fn lines_text(lines: &[usize]) -> String {
    let names: Vec<String> = lines.iter().map(usize::to_string).collect();
    match names.as_slice() {
        [one] => format!("line {one}"),
        [rest @ .., last] => format!("lines {} and {last}", rest.join(", ")),
        [] => String::new(),
    }
}

/// What `side` did to the file `base` holds: "changed lines 2 and 9", "added it",
/// "deleted it".
fn side_said(base: &Side, side: &Side) -> String {
    match (base, side) {
        (Side::Absent, Side::Absent) => "left it out".to_owned(),
        (Side::Absent, _) => "added it".to_owned(),
        (_, Side::Absent) => "deleted it".to_owned(),
        (Side::Text(base), Side::Text(side)) => {
            let lines = changed_lines(&patch::unified(base, side));
            if lines.is_empty() {
                "kept it as it was".to_owned()
            } else {
                format!("changed {}", lines_text(&lines))
            }
        }
        _ => "changed it".to_owned(),
    }
}

/// What each side did to a conflicted file, ours named `ours_name`: "Live changed
/// line 2. New files: changed lines 2 and 9."
pub(super) fn sides_text(ours_name: &str, base: &Side, ours: &Side, theirs: &Side) -> String {
    format!(
        "{ours_name} {}. New files: {}.",
        side_said(base, ours),
        side_said(base, theirs)
    )
}

/// The four steps, and which one is now (0-based): bring the files in,
/// resolve, check older versions, validate and publish.
pub(super) fn current_step(in_draft: bool, open_conflicts: usize, unchecked_older: usize) -> usize {
    if !in_draft {
        0
    } else if open_conflicts > 0 {
        1
    } else if unchecked_older > 0 {
        2
    } else {
        3
    }
}

/// The resolve step's label: "Resolve conflicts · 1 of 2" while resolving.
pub(super) fn resolve_label(now: usize, open: usize, total: usize) -> String {
    if now == 1 && total > 0 {
        format!("Resolve conflicts \u{00B7} {} of {total}", total - open + 1)
    } else {
        "Resolve conflicts".to_owned()
    }
}

/// "1 conflict and 1 older version left.", or `None` when every file has a
/// choice.
pub(super) fn remaining_text(open: usize, unchecked: usize) -> Option<String> {
    let plural = |n: usize, one: &str, many: &str| {
        if n == 1 {
            format!("1 {one}")
        } else {
            format!("{n} {many}")
        }
    };
    let parts: Vec<String> = [
        (open > 0).then(|| plural(open, "conflict", "conflicts")),
        (unchecked > 0).then(|| plural(unchecked, "older version", "older versions")),
    ]
    .into_iter()
    .flatten()
    .collect();
    (!parts.is_empty()).then(|| format!("{} left.", parts.join(" and ")))
}

/// How many of the new files conflict, as the heading's line says it.
pub(super) fn conflicts_sentence(n: usize) -> String {
    match n {
        0 => "None of them conflicts with live edits".to_owned(),
        1 => "One of them conflicts with live edits".to_owned(),
        n => format!("{n} of them conflict with live edits"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_conflict_says_which_lines_each_side_changed() {
        let base = "1\n2\n3\n4\n5\n6\n7\n8\n";
        let ours = "1\nTWO\n3\n4\n5\n6\n7\n8\n";
        let theirs = "1\nzwei\n3\n4\n5\n6\n7\n8\nnine\n";
        assert_eq!(changed_lines(&patch::unified(base, ours)), vec![2]);
        assert_eq!(changed_lines(&patch::unified(base, theirs)), vec![2, 9]);
        let text = |t: &str| Side::Text(t.to_owned());
        assert_eq!(
            sides_text("Live", &text(base), &text(ours), &text(theirs)),
            "Live changed line 2. New files: changed lines 2 and 9."
        );
        let image = Side::Binary {
            size: 3,
            sha256: "ab".into(),
            base64: "AAEC".into(),
        };
        assert_eq!(
            sides_text("Ours", &text(base), &Side::Absent, &image),
            "Ours deleted it. New files: changed it."
        );
        assert_eq!(
            sides_text("Live", &Side::Absent, &text(ours), &text(theirs)),
            "Live added it. New files: added it."
        );
    }

    #[test]
    fn a_side_reads_from_the_routes_content() {
        let file = |encoding: &str| FileContent {
            path: "a".into(),
            sha256: "s".into(),
            size: 4,
            encoding: encoding.into(),
            content: "text".into(),
        };
        assert_eq!(Side::of(None), Side::Absent);
        assert_eq!(Side::of(Some(file("utf8"))), Side::Text("text".into()));
        assert_eq!(
            Side::of(Some(file("base64"))),
            Side::Binary {
                size: 4,
                sha256: "s".into(),
                base64: "text".into(),
            }
        );
    }

    #[test]
    fn the_steps_follow_what_is_left() {
        assert_eq!(current_step(false, 2, 1), 0);
        assert_eq!(current_step(true, 1, 1), 1);
        assert_eq!(current_step(true, 0, 1), 2);
        assert_eq!(current_step(true, 0, 0), 3);
        assert_eq!(resolve_label(1, 1, 2), "Resolve conflicts \u{00B7} 2 of 2");
        assert_eq!(resolve_label(2, 0, 2), "Resolve conflicts");
    }

    #[test]
    fn the_banner_counts_what_is_left() {
        assert_eq!(
            remaining_text(1, 1).as_deref(),
            Some("1 conflict and 1 older version left.")
        );
        assert_eq!(remaining_text(2, 0).as_deref(), Some("2 conflicts left."));
        assert_eq!(
            remaining_text(0, 3).as_deref(),
            Some("3 older versions left.")
        );
        assert_eq!(remaining_text(0, 0), None);
        assert_eq!(conflicts_sentence(2), "2 of them conflict with live edits");
    }
}
