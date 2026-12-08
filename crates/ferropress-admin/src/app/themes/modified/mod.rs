//! Modified against files (`#themes/<id>/modified`): each path where live (or
//! the draft) differs from the theme's files, which revisions changed it, its
//! diff, and a reset that puts the files' version into the draft, with undo.
//!
//! Design: `docs/design/mockups/theme-editing/modified.html`. The pure rules
//! are here; the markup in [`view`], the reset and its undo in [`reset`].

mod reset;
mod view;

use rinch::prelude::*;
use wasm_bindgen_futures::spawn_local;

use super::super::Load;
use super::shared::Ctx;
use crate::api::themes::{self as api, At, FileDiff, FileWrite, Rev, ThemeSummary};
pub(super) use view::modified_view;

/// Revisions read to say which ones changed each path.
const REVISIONS_READ: usize = 100;

/// One path that differs from the files.
#[derive(Clone, Debug, PartialEq)]
struct Row {
    file: FileDiff,
    /// The revisions on these files that changed the path (oldest first).
    by: Vec<u64>,
    /// Changed in the draft but not live (only when comparing the draft).
    draft_only: bool,
}

/// The last reset: what it reset, and how to put the draft back.
#[derive(Clone, Debug, PartialEq)]
struct Done {
    paths: Vec<String>,
    /// The writes that put each path back as it was before the reset (an
    /// image or a font as base64).
    undo: Vec<FileWrite>,
    /// The draft version the reset left.
    draft_version: u64,
}

/// The screen's state. All signals, so it is `Copy`.
#[derive(Clone, Copy)]
pub(super) struct ModifiedState {
    theme: Signal<String>,
    load: Signal<Load>,
    error: Signal<String>,
    /// What is compared with the files: [`At::Live`] or [`At::Draft`].
    against: Signal<At>,
    rows: Signal<Vec<Row>>,
    /// Rows showing their diff.
    open: Signal<Vec<String>>,
    busy: Signal<bool>,
    done: Signal<Option<Done>>,
    notice: Signal<String>,
    ctx: Ctx,
}

impl ModifiedState {
    pub(super) fn new(ctx: Ctx) -> Self {
        ModifiedState {
            theme: Signal::new(String::new()),
            load: Signal::new(Load::Loading),
            error: Signal::new(String::new()),
            against: Signal::new(At::Live),
            rows: Signal::new(Vec::new()),
            open: Signal::new(Vec::new()),
            busy: Signal::new(false),
            done: Signal::new(None),
            notice: Signal::new(String::new()),
            ctx,
        }
    }

    /// Show theme `id` against its files, starting from live.
    pub(super) fn open(self, id: String) {
        self.theme.set(id);
        self.against.set(At::Live);
        self.done.set(None);
        self.notice.set(String::new());
        // A reset still in flight from an earlier visit answers into an older
        // generation and is dropped, so nothing would clear its flag.
        self.busy.set(false);
        self.reload();
    }

    fn id(self) -> String {
        self.theme.get()
    }

    /// Compare `at` (live or the draft) with the files.
    fn compare_with(self, at: At) {
        if self.against.get() != at {
            self.against.set(at);
            self.done.set(None);
            self.reload();
        }
    }

    /// Read the summary, the diff and the revisions again.
    fn reload(self) {
        self.load.set(Load::Loading);
        let id = self.id();
        let against = self.against.get();
        let generation = self.ctx.now();
        spawn_local(async move {
            let loaded = load_rows(self.ctx, &id, against).await;
            if !self.ctx.current(generation) {
                return;
            }
            match loaded {
                Ok(rows) => {
                    self.open.set(
                        rows.first()
                            .map(|r| r.file.path.clone())
                            .into_iter()
                            .collect(),
                    );
                    self.rows.set(rows);
                    self.load.set(Load::Ready);
                }
                Err(e) => {
                    if let Some(message) = self.ctx.failed(&e) {
                        self.error.set(message);
                        self.load.set(Load::Error);
                    }
                }
            }
        });
    }

    /// Show or hide `path`'s diff.
    fn toggle(self, path: &str) {
        self.open.update(|open| {
            if let Some(i) = open.iter().position(|p| p == path) {
                open.remove(i);
            } else {
                open.push(path.to_owned());
            }
        });
    }
}

/// The rows for `against`: the diff from the files, each path with the
/// revisions that changed it, and (for the draft) whether live has it too.
/// None for a theme with no files to compare with, whose screen says so
/// without asking the server for a comparison.
async fn load_rows(ctx: Ctx, id: &str, against: At) -> Result<Vec<Row>, api::ThemeError> {
    let summary = ctx.fetch_summary(id).await?;
    if !has_files(&summary) {
        return Ok(Vec::new());
    }
    let against = if summary.draft.is_some() {
        against
    } else {
        At::Live
    };
    let diff = api::diff(id, At::Base, against).await?;
    let live_paths: Option<Vec<String>> = if against == At::Draft {
        let live = api::diff(id, At::Base, At::Live).await?;
        Some(live.files.into_iter().map(|f| f.path).collect())
    } else {
        None
    };
    let page = api::list_revisions(id, REVISIONS_READ, None, None).await?;
    let base = summary.base.map(|b| b.hash).unwrap_or_default();
    Ok(diff
        .files
        .into_iter()
        .map(|file| Row {
            by: changed_by(
                &page.revisions,
                &base,
                summary.live_revision.unwrap_or(0),
                &file.path,
            ),
            draft_only: live_paths
                .as_ref()
                .is_some_and(|live| !live.contains(&file.path)),
            file,
        })
        .collect())
}

/// Whether `summary`'s theme has files to compare with: not store-owned
/// (`Ctx::store_owned`, which the screen shows from the same summary).
fn has_files(summary: &ThemeSummary) -> bool {
    summary.kind != "store"
}

/// The revisions published on the files `base` (edits, not the deploy that
/// brought them), up to `live`, that changed `path`: oldest first.
fn changed_by(revisions: &[Rev], base: &str, live: u64, path: &str) -> Vec<u64> {
    let mut by: Vec<u64> = revisions
        .iter()
        .filter(|r| r.number <= live && r.base_hash == base && r.source != "deploy")
        .filter(|r| r.changes.entries().iter().any(|(p, _)| p == path))
        .map(|r| r.number)
        .collect();
    by.sort_unstable();
    by
}

/// What a row says about its path: "Changed by r33 and r36", "Added by r32;
/// the files don't have it", "Deleted by r32; the files still have it".
fn what_text(status: &str, by: &[u64]) -> String {
    let who = if by.is_empty() {
        "since the files".to_owned()
    } else {
        format!("by {}", super::timeline::list_revisions(by))
    };
    match status {
        "added" => format!("Added {who}; the files don\u{2019}t have it"),
        "deleted" => format!("Deleted {who}; the files still have it"),
        _ => format!("Changed {who}"),
    }
}

/// The reset button's label for a path in `status`.
fn reset_label(status: &str) -> &'static str {
    match status {
        "added" => "Reset: remove",
        "deleted" => "Reset: restore",
        _ => "Reset to files",
    }
}

/// The screen's heading: "5 files differ from the files", "Same as its files".
fn heading(count: usize) -> String {
    match count {
        0 => "Same as its files".to_owned(),
        1 => "1 file differs from the files".to_owned(),
        n => format!("{n} files differ from the files"),
    }
}

/// What the banner after a reset says.
fn done_text(paths: &[String]) -> String {
    match paths {
        [one] => format!("{one} is reset to the files in the draft."),
        many => format!(
            "{} are reset to the files in the draft.",
            super::files::count_files(many.len())
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::themes::Changes;

    fn rev(number: u64, source: &str, base: &str, modified: &[&str]) -> Rev {
        Rev {
            number,
            source: source.to_owned(),
            base_hash: base.to_owned(),
            changes: Changes {
                modified: modified.iter().map(|p| (*p).to_owned()).collect(),
                ..Changes::default()
            },
            ..Rev::default()
        }
    }

    #[test]
    fn a_path_is_changed_by_the_edits_on_these_files_up_to_live() {
        let revisions = vec![
            rev(37, "admin", "new", &["site.css"]),
            rev(36, "mcp", "new", &["site.css"]),
            rev(34, "deploy", "new", &["site.css", "post.html"]),
            rev(33, "admin", "new", &["site.css"]),
            rev(31, "admin", "old", &["site.css"]),
        ];
        // r37 is past live (an unpublished head), r34 brought the files, r31
        // was on older files.
        assert_eq!(changed_by(&revisions, "new", 36, "site.css"), vec![33, 36]);
        assert!(changed_by(&revisions, "new", 36, "post.html").is_empty());
    }

    #[test]
    fn each_row_says_what_happened_to_its_path() {
        assert_eq!(what_text("modified", &[33, 36]), "Changed by r33 and r36");
        assert_eq!(
            what_text("added", &[32]),
            "Added by r32; the files don\u{2019}t have it"
        );
        assert_eq!(
            what_text("deleted", &[32]),
            "Deleted by r32; the files still have it"
        );
        assert_eq!(what_text("modified", &[]), "Changed since the files");
        assert_eq!(reset_label("added"), "Reset: remove");
        assert_eq!(reset_label("deleted"), "Reset: restore");
        assert_eq!(reset_label("modified"), "Reset to files");
    }

    #[test]
    fn only_a_theme_with_files_is_compared_with_them() {
        let theme = |kind: &str| ThemeSummary {
            kind: kind.to_owned(),
            ..ThemeSummary::default()
        };
        assert!(!has_files(&theme("store")));
        assert!(has_files(&theme("files")));
        assert!(has_files(&theme("built_in")));
    }

    #[test]
    fn the_heading_and_the_reset_banner_count_files() {
        assert_eq!(heading(0), "Same as its files");
        assert_eq!(heading(1), "1 file differs from the files");
        assert_eq!(heading(5), "5 files differ from the files");
        assert_eq!(
            done_text(&["post.html".to_owned()]),
            "post.html is reset to the files in the draft."
        );
        assert_eq!(
            done_text(&["a".to_owned(), "b".to_owned()]),
            "2 files are reset to the files in the draft."
        );
    }
}
