//! The editor's rules, as plain data: which files the draft deleted, what the
//! bar says, when Publish is allowed, which tab carries an error mark, and
//! whether a new file's path is one a theme can hold. Pure, so tested here.

use super::super::files::{file_name, status_mark, tree_groups};
use crate::api::themes::{FileEntry, Issue, ThemeSummary};

/// Where the editor reads from: the draft once there is one, else live.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Source {
    Draft,
    Live,
}

/// What the theme's state says the editor shows.
pub(super) fn source(summary: &ThemeSummary) -> Source {
    if summary.draft.is_some() {
        Source::Draft
    } else {
        Source::Live
    }
}

/// The paths the draft deleted that live still has: changed in the draft, but
/// gone from the draft's listing (or listed as deleted). They show in the tree
/// with Restore, which puts live's version back.
pub(super) fn draft_deleted(changed: &[String], listing: &[FileEntry]) -> Vec<String> {
    let mut out: Vec<String> = changed
        .iter()
        .filter(|path| {
            listing
                .iter()
                .find(|f| &f.path == *path)
                .is_none_or(|f| f.status == "deleted")
        })
        .cloned()
        .collect();
    out.sort();
    out
}

/// One line of the file tree: a folder's label, or a file.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct TreeRow {
    /// Everything the row shows, so a row whose marks change is drawn again.
    pub(super) key: String,
    /// The file's path ("" for a folder label).
    pub(super) path: String,
    /// What the row says: the file's name, or the folder's path.
    pub(super) label: String,
    pub(super) is_dir: bool,
    /// Inside a folder (indented).
    pub(super) nested: bool,
    /// Its mark against the theme's files: letter, class, meaning.
    pub(super) mark: Option<(&'static str, &'static str, &'static str)>,
    /// Changed in the draft against live.
    pub(super) in_draft: bool,
    /// Deleted in the draft (live still has it): struck through, with Restore.
    pub(super) draft_deleted: bool,
}

/// The tree's lines: the listing grouped by folder (root files first), with
/// the files the draft deleted put back in their places, struck through.
pub(super) fn tree_rows(listing: &[FileEntry], changed: &[String]) -> Vec<TreeRow> {
    let deleted = draft_deleted(changed, listing);
    let mut files: Vec<FileEntry> = listing
        .iter()
        .filter(|f| !deleted.contains(&f.path))
        .cloned()
        .collect();
    files.extend(deleted.iter().map(|path| FileEntry {
        path: path.clone(),
        status: "draft-deleted".to_owned(),
        ..FileEntry::default()
    }));
    let mut rows = Vec::new();
    for group in tree_groups(&files) {
        let nested = !group.dir.is_empty();
        if nested {
            rows.push(TreeRow {
                key: format!("dir:{}", group.dir),
                path: String::new(),
                label: group.dir.clone(),
                is_dir: true,
                nested: false,
                mark: None,
                in_draft: false,
                draft_deleted: false,
            });
        }
        for file in group.files {
            let draft_deleted = file.status == "draft-deleted";
            let in_draft = changed.contains(&file.path);
            let mark = status_mark(&file.status);
            rows.push(TreeRow {
                key: format!("{}|{}|{in_draft}", file.path, file.status),
                label: file_name(&file.path).to_owned(),
                path: file.path,
                is_dir: false,
                nested,
                mark,
                in_draft,
                draft_deleted,
            });
        }
    }
    rows
}

/// The draft's problem marks: whether `path` has an error among `problems`.
pub(super) fn has_error(problems: &[Issue], path: &str) -> bool {
    problems
        .iter()
        .any(|p| p.is_error() && p.path.as_deref() == Some(path))
}

/// Whether the draft is no longer at `ours`, the version this editor last
/// wrote or read: someone else wrote to it, published it or discarded it. A
/// publish answered 409 for this reason only; its other 409s (live or the
/// files moved under the draft) leave the draft where it was.
pub(super) fn draft_moved(summary: &ThemeSummary, ours: u64) -> bool {
    summary.draft.as_ref().map_or(0, |d| d.version) != ours
}

/// Why Publish is not allowed yet, or `None` when it is. `validated` is the
/// draft version the last passing validation ran on.
pub(super) fn publish_blocker(
    summary: &ThemeSummary,
    draft_version: u64,
    unsaved: bool,
    validated: Option<u64>,
    errors: usize,
) -> Option<String> {
    let draft = summary.draft.as_ref()?;
    if draft_version == 0 {
        return Some("Nothing to publish".to_owned());
    }
    if !draft.conflicts.is_empty() {
        return Some("Resolve the conflicts to publish".to_owned());
    }
    if summary.deploy_outside_draft() {
        return Some("Bring in the waiting files to publish".to_owned());
    }
    if summary
        .live_revision
        .is_some_and(|live| live != draft.from_revision)
    {
        return Some("Update the draft to publish".to_owned());
    }
    if unsaved {
        return Some("Saving\u{2026}".to_owned());
    }
    if errors > 0 {
        return Some(match errors {
            1 => "Fix 1 error to publish".to_owned(),
            n => format!("Fix {n} errors to publish"),
        });
    }
    if validated != Some(draft_version) {
        return Some("Validate to publish".to_owned());
    }
    None
}

/// Whether a new file's path is one a theme can hold, or why not. The server
/// checks again; this catches the mistakes a person makes typing it.
pub(super) fn check_new_path(path: &str, existing: &[FileEntry]) -> Result<String, &'static str> {
    let path = path.trim().trim_start_matches("./");
    if path.is_empty() {
        return Err("Type the file\u{2019}s path, such as page-chapter.html or assets/print.css.");
    }
    check_path_shape(path)?;
    if existing
        .iter()
        .any(|f| f.path == path && f.status != "deleted")
    {
        return Err("The theme already has a file there.");
    }
    Ok(path.to_owned())
}

/// Whether `path` (not empty) is shaped like a path inside a theme: relative,
/// `/` between folders, no empty, `.` or `..` parts, and a file name at the end.
pub(super) fn check_path_shape(path: &str) -> Result<(), &'static str> {
    if path.starts_with('/') || path.contains('\\') {
        return Err("Use a path inside the theme, with / between folders.");
    }
    if path.ends_with('/') {
        return Err("Add the file\u{2019}s name after the folder.");
    }
    if path
        .split('/')
        .any(|part| part.is_empty() || part == "." || part == "..")
    {
        return Err("A path can\u{2019}t have empty parts, . or ...");
    }
    Ok(())
}

/// The bar's "· 3 files changed".
pub(super) fn changed_text(n: usize) -> String {
    match n {
        1 => "\u{00B7} 1 file changed".to_owned(),
        n => format!("\u{00B7} {n} files changed"),
    }
}

/// `HH:MM`, 24-hour, for "saved 14:21" and "validated 14:22".
pub(super) fn clock(hours: u32, minutes: u32) -> String {
    format!("{hours:02}:{minutes:02}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::themes::{DraftSummary, PendingSummary};

    fn entry(path: &str, status: &str) -> FileEntry {
        FileEntry {
            path: path.into(),
            status: status.into(),
            ..FileEntry::default()
        }
    }

    fn with_draft(from: u64, live: u64) -> ThemeSummary {
        ThemeSummary {
            live_revision: Some(live),
            draft: Some(DraftSummary {
                version: 4,
                from_revision: from,
                ..DraftSummary::default()
            }),
            ..ThemeSummary::default()
        }
    }

    #[test]
    fn only_another_version_or_no_draft_means_the_draft_moved() {
        let summary = with_draft(3, 3);
        assert!(!draft_moved(&summary, 4));
        assert!(draft_moved(&summary, 3));
        assert!(draft_moved(&ThemeSummary::default(), 4));
        assert!(!draft_moved(&ThemeSummary::default(), 0));
    }

    #[test]
    fn a_path_the_draft_dropped_is_deleted_in_the_draft() {
        let listing = [entry("a.html", "modified"), entry("old.html", "deleted")];
        let changed = ["a.html".into(), "old.html".into(), "print.css".into()];
        assert_eq!(
            draft_deleted(&changed, &listing),
            vec!["old.html", "print.css"]
        );
    }

    #[test]
    fn the_tree_puts_draft_deleted_files_back_in_their_folder() {
        let listing = [
            entry("theme.toml", "unchanged"),
            entry("partials/card.html", "modified"),
            entry("partials/old.html", "deleted"),
        ];
        let changed = ["partials/card.html".into(), "partials/gone.html".into()];
        let rows = tree_rows(&listing, &changed);
        let lines: Vec<(&str, bool, bool, bool, Option<&str>)> = rows
            .iter()
            .map(|r| {
                (
                    r.label.as_str(),
                    r.nested,
                    r.in_draft,
                    r.draft_deleted,
                    r.mark.map(|m| m.0),
                )
            })
            .collect();
        assert_eq!(
            lines,
            vec![
                ("theme.toml", false, false, false, None),
                ("partials/", false, false, false, None),
                ("card.html", true, true, false, Some("M")),
                ("gone.html", true, true, true, None),
                ("old.html", true, false, false, Some("D")),
            ]
        );
        assert!(rows[1].is_dir);
        assert_ne!(
            rows[2].key,
            tree_rows(&[entry("partials/card.html", "unchanged")], &[])[1].key
        );
    }

    #[test]
    fn publish_waits_for_a_passing_validation_of_this_draft() {
        let s = with_draft(36, 36);
        assert_eq!(
            publish_blocker(&s, 4, false, None, 0).as_deref(),
            Some("Validate to publish")
        );
        assert_eq!(
            publish_blocker(&s, 4, false, Some(3), 0).as_deref(),
            Some("Validate to publish")
        );
        assert_eq!(publish_blocker(&s, 4, false, Some(4), 0), None);
        assert_eq!(
            publish_blocker(&s, 4, false, Some(4), 2).as_deref(),
            Some("Fix 2 errors to publish")
        );
        assert_eq!(
            publish_blocker(&s, 4, true, Some(4), 0).as_deref(),
            Some("Saving\u{2026}")
        );
        assert_eq!(
            publish_blocker(&with_draft(35, 36), 4, false, Some(4), 0).as_deref(),
            Some("Update the draft to publish")
        );
        let mut waiting = with_draft(36, 36);
        waiting.pending_rebase = Some(PendingSummary {
            onto: "new".into(),
            ..PendingSummary::default()
        });
        assert_eq!(
            publish_blocker(&waiting, 4, false, Some(4), 0).as_deref(),
            Some("Bring in the waiting files to publish")
        );
        // Rebased onto the deploy: its files are in the draft, which publishes.
        waiting.draft.as_mut().unwrap().base = "new".into();
        assert_eq!(publish_blocker(&waiting, 4, false, Some(4), 0), None);
        let mut conflicted = with_draft(36, 36);
        conflicted.draft.as_mut().unwrap().conflicts = vec!["x".into()];
        assert_eq!(
            publish_blocker(&conflicted, 4, false, Some(4), 0).as_deref(),
            Some("Resolve the conflicts to publish")
        );
        assert_eq!(
            publish_blocker(&ThemeSummary::default(), 0, false, None, 0),
            None
        );
    }

    #[test]
    fn new_paths_must_sit_inside_the_theme() {
        let existing = [
            entry("base.html", "unchanged"),
            entry("gone.html", "deleted"),
        ];
        assert_eq!(
            check_new_path(" partials/x.html ", &existing).as_deref(),
            Ok("partials/x.html")
        );
        assert_eq!(check_new_path("./a.css", &existing).as_deref(), Ok("a.css"));
        assert_eq!(
            check_new_path("gone.html", &existing).as_deref(),
            Ok("gone.html")
        );
        for bad in [
            "",
            "/abs.html",
            "a/../b",
            "a//b",
            "dir/",
            "base.html",
            "a\\b",
        ] {
            assert!(check_new_path(bad, &existing).is_err(), "{bad:?}");
        }
        assert_eq!(
            check_new_path("dir/", &existing),
            Err("Add the file\u{2019}s name after the folder.")
        );
    }

    #[test]
    fn error_marks_and_bar_text() {
        let problems = [
            Issue {
                severity: "error".into(),
                path: Some("a.html".into()),
                ..Issue::default()
            },
            Issue {
                severity: "warning".into(),
                path: Some("b.css".into()),
                ..Issue::default()
            },
        ];
        assert!(has_error(&problems, "a.html"));
        assert!(!has_error(&problems, "b.css"));
        assert_eq!(changed_text(1), "\u{00B7} 1 file changed");
        assert_eq!(changed_text(3), "\u{00B7} 3 files changed");
        assert_eq!(clock(9, 5), "09:05");
        assert_eq!(source(&with_draft(1, 1)), Source::Draft);
        assert_eq!(source(&ThemeSummary::default()), Source::Live);
    }
}
