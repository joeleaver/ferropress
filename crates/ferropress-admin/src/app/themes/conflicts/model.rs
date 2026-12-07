//! The conflicts screen's pure rules: a file's text on each side, the old
//! base rebuilt from live's text and patch, whether the new files are in the
//! draft yet, the progress steps, and the sentences the screen writes.

use super::super::patch::{self, LineKind};
use crate::api::themes::FileDiff;

/// One side's version of a file.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Side {
    Text(String),
    /// The side doesn't have the file.
    Absent,
    /// Not text: no diff or write here.
    Binary,
}

impl Side {
    /// The text, with an absent file read as empty (for a diff); `None` for a
    /// non-text file.
    pub(super) fn text_or_empty(&self) -> Option<&str> {
        match self {
            Side::Text(t) => Some(t),
            Side::Absent => Some(""),
            Side::Binary => None,
        }
    }
}

/// The version of a file in live's files (its old base), from live's version
/// and live's diff from those files: unchanged when live didn't touch it,
/// absent when live added it, else live's patch run backwards. `None` when the
/// patch doesn't match live's text, so no made-up base is shown.
pub(super) fn old_base(live: &Side, change: Option<&FileDiff>) -> Option<Side> {
    let Some(change) = change else {
        return Some(live.clone());
    };
    if change.status == "added" {
        return Some(Side::Absent);
    }
    let (Some(text), Some(p)) = (live.text_or_empty(), change.patch.as_deref()) else {
        return Some(Side::Binary);
    };
    patch::reverse_apply(text, p).map(Side::Text)
}

/// Whether the deploy's new files are in the draft: the draft's base (`base_now`)
/// differs from live's at a path the deploy changed. When the old base couldn't
/// be rebuilt, an open conflict in the draft still says so.
pub(super) fn brought_in(
    has_draft: bool,
    draft_has_conflicts: bool,
    base_now: &Side,
    old: Option<&Side>,
) -> bool {
    has_draft
        && match old {
            Some(old) => old != base_now,
            None => draft_has_conflicts,
        }
}

/// The diff from `old` to `new`, when both are text.
pub(super) fn side_patch(old: &Side, new: &Side) -> Option<String> {
    Some(patch::unified(old.text_or_empty()?, new.text_or_empty()?))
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

/// What each side did to a conflicted file: "Live changed line 2. New files:
/// changed lines 2 and 9."
pub(super) fn sides_text(ours: Option<&str>, theirs: Option<&str>) -> String {
    let said = |patch: Option<&str>| match patch.map(changed_lines) {
        Some(lines) if !lines.is_empty() => format!("changed {}", lines_text(&lines)),
        Some(_) => "removed it".to_owned(),
        None => "changed it".to_owned(),
    };
    format!("Live {}. New files: {}.", said(ours), said(theirs))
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

    fn change(status: &str, patch: Option<&str>) -> FileDiff {
        FileDiff {
            path: "a.html".to_owned(),
            status: status.to_owned(),
            patch: patch.map(str::to_owned),
            binary: None,
        }
    }

    #[test]
    fn the_old_base_is_live_run_backwards() {
        let old = "one\ntwo\nthree\n";
        let live = "one\nTWO\nthree\n";
        let p = patch::unified(old, live);
        let live_side = Side::Text(live.to_owned());
        assert_eq!(
            old_base(&live_side, Some(&change("modified", Some(&p)))),
            Some(Side::Text(old.to_owned()))
        );
        // Untouched by live: the same text. Added by live: the base lacks it.
        assert_eq!(old_base(&live_side, None), Some(live_side.clone()));
        assert_eq!(
            old_base(&live_side, Some(&change("added", Some(&p)))),
            Some(Side::Absent)
        );
        // Deleted by live: rebuilt from the empty text.
        let gone = patch::unified(old, "");
        assert_eq!(
            old_base(&Side::Absent, Some(&change("deleted", Some(&gone)))),
            Some(Side::Text(old.to_owned()))
        );
        // A patch that doesn't fit live's text rebuilds nothing.
        assert_eq!(
            old_base(
                &Side::Text("else\n".to_owned()),
                Some(&change("modified", Some(&p)))
            ),
            None
        );
    }

    #[test]
    fn the_new_files_are_in_the_draft_when_its_base_moved() {
        let old = Side::Text("a\n".to_owned());
        let new = Side::Text("b\n".to_owned());
        assert!(brought_in(true, false, &new, Some(&old)));
        assert!(!brought_in(true, true, &old, Some(&old)));
        assert!(!brought_in(false, false, &new, Some(&old)));
        // No rebuilt base: an open conflict says the merge happened.
        assert!(brought_in(true, true, &new, None));
        assert!(!brought_in(true, false, &new, None));
    }

    #[test]
    fn a_conflict_says_which_lines_each_side_changed() {
        let base = "1\n2\n3\n4\n5\n6\n7\n8\n";
        let ours = patch::unified(base, "1\nTWO\n3\n4\n5\n6\n7\n8\n");
        let theirs = patch::unified(base, "1\nzwei\n3\n4\n5\n6\n7\n8\nnine\n");
        assert_eq!(changed_lines(&ours), vec![2]);
        assert_eq!(changed_lines(&theirs), vec![2, 9]);
        assert_eq!(
            sides_text(Some(&ours), Some(&theirs)),
            "Live changed line 2. New files: changed lines 2 and 9."
        );
        assert_eq!(
            sides_text(None, None),
            "Live changed it. New files: changed it."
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
