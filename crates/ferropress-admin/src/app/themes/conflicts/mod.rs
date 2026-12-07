//! Conflicts (`#themes/<id>/conflicts`): a deploy whose new files clash with
//! live edits waits here. Bring the new files into the draft (a rebase), give
//! each conflicted file a side, check the files the deploy takes back to an
//! older version, then validate and publish.
//!
//! Design: `docs/design/mockups/theme-editing/conflicts.html`. The pure rules
//! are in [`model`], loading here, the actions in [`actions`], the markup in
//! [`view`] and [`rows`].
//!
//! No route reads a conflict's old base or tells which files the draft sits
//! on, so both come from what the routes do give: `base` read alone is the
//! draft's base (the new files, once brought in), and live's diff from its own
//! base, run backwards over live's text, rebuilds the old base.

mod actions;
mod model;
mod rows;
mod view;

use rinch::prelude::*;
use wasm_bindgen_futures::spawn_local;

use super::super::Load;
use super::editor::EditorState;
use super::shared::Ctx;
use crate::api::themes::{self as api, At, FileDiff, Issue, PendingSummary, ThemeError};
use model::Side;
pub(super) use view::conflicts_view;

/// The side a person gave a conflicted file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Choice {
    /// Still to choose (the draft holds live's version meanwhile).
    Open,
    Ours,
    Theirs,
    /// Resolved before this visit: the routes don't say how.
    Resolved,
}

/// One conflicted file.
#[derive(Clone, Debug, PartialEq)]
struct Conflict {
    path: String,
    live: Side,
    theirs: Side,
    /// Live's diff from the old files, and the new files' diff from them.
    ours_patch: Option<String>,
    theirs_patch: Option<String>,
    choice: Choice,
}

/// What a person made of a file the deploy takes back to an older version.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum OlderChoice {
    Unchecked,
    TakeOlder,
    KeepLive,
}

/// One file the deploy takes back to an older version.
#[derive(Clone, Debug, PartialEq)]
struct Older {
    path: String,
    live: Side,
    older: Side,
    /// From live to the older version.
    patch: Option<String>,
    choice: OlderChoice,
}

/// The last validation of the draft.
#[derive(Clone, Debug, PartialEq)]
struct Checked {
    at_ms: f64,
    problems: Vec<Issue>,
}

/// The screen's state. All signals, so it is `Copy`.
#[derive(Clone, Copy)]
pub(super) struct ConflictsState {
    theme: Signal<String>,
    load: Signal<Load>,
    error: Signal<String>,
    pending: Signal<Option<PendingSummary>>,
    /// The new files are in the draft.
    in_draft: Signal<bool>,
    conflicts: Signal<Vec<Conflict>>,
    older: Signal<Vec<Older>>,
    /// The other files the draft changes from live: merged with nothing to do.
    clean: Signal<Vec<FileDiff>>,
    /// The choices made on this visit (the routes keep only that a conflict
    /// was resolved, and nothing about older versions).
    chosen: Signal<Vec<(String, Choice)>>,
    older_chosen: Signal<Vec<(String, OlderChoice)>>,
    /// Resolved files opened again to change their side.
    reopened: Signal<Vec<String>>,
    /// Rows showing their diff.
    open: Signal<Vec<String>>,
    busy: Signal<bool>,
    notice: Signal<String>,
    /// Bringing the files in was refused: why.
    rebase_error: Signal<String>,
    checked: Signal<Option<Checked>>,
    validating: Signal<bool>,
    editor: EditorState,
    ctx: Ctx,
}

impl ConflictsState {
    pub(super) fn new(ctx: Ctx, editor: EditorState) -> Self {
        ConflictsState {
            theme: Signal::new(String::new()),
            load: Signal::new(Load::Loading),
            error: Signal::new(String::new()),
            pending: Signal::new(None),
            in_draft: Signal::new(false),
            conflicts: Signal::new(Vec::new()),
            older: Signal::new(Vec::new()),
            clean: Signal::new(Vec::new()),
            chosen: Signal::new(Vec::new()),
            older_chosen: Signal::new(Vec::new()),
            reopened: Signal::new(Vec::new()),
            open: Signal::new(Vec::new()),
            busy: Signal::new(false),
            notice: Signal::new(String::new()),
            rebase_error: Signal::new(String::new()),
            checked: Signal::new(None),
            validating: Signal::new(false),
            editor,
            ctx,
        }
    }

    /// Show theme `id`'s waiting deploy.
    pub(super) fn open(self, id: String) {
        if self.theme.get() != id {
            self.chosen.set(Vec::new());
            self.older_chosen.set(Vec::new());
        }
        self.theme.set(id);
        self.notice.set(String::new());
        self.rebase_error.set(String::new());
        self.reload();
    }

    fn id(self) -> String {
        self.theme.get()
    }

    /// Read everything again.
    fn reload(self) {
        if self.load.get() != Load::Ready {
            self.load.set(Load::Loading);
        }
        self.reopened.set(Vec::new());
        self.checked.set(None);
        let id = self.id();
        let generation = self.ctx.now();
        spawn_local(async move {
            let result = self.read(&id).await;
            if !self.ctx.current(generation) {
                return;
            }
            match result {
                Ok(()) => self.load.set(Load::Ready),
                Err(e) => {
                    if let Some(message) = self.ctx.failed(&e) {
                        self.error.set(message);
                        self.load.set(Load::Error);
                    }
                }
            }
        });
    }

    /// Read the deploy, and (once it is in the draft) each file's sides.
    async fn read(self, id: &str) -> Result<(), ThemeError> {
        let summary = self.ctx.fetch_summary(id).await?;
        let Some(pending) = summary.pending_rebase.clone() else {
            self.pending.set(None);
            return Ok(());
        };
        let open_conflicts: Vec<String> = summary
            .draft
            .as_ref()
            .map(|d| d.conflicts.clone())
            .unwrap_or_default();
        // Live's diff from its own files (`base` beside live is live's base).
        let live_diff = api::diff(id, At::Base, At::Live).await?.files;
        let change = |path: &str| live_diff.iter().find(|f| f.path == path);
        let probe = pending
            .conflicts
            .first()
            .or_else(|| pending.older_versions.first())
            .cloned();
        let in_draft = match probe {
            Some(path) => {
                let live = side(id, &path, At::Live).await?;
                let base_now = side(id, &path, At::Base).await?;
                let old = model::old_base(&live, change(&path));
                model::brought_in(
                    summary.draft.is_some(),
                    !open_conflicts.is_empty(),
                    &base_now,
                    old.as_ref(),
                )
            }
            None => summary.draft.is_some(),
        };
        let mut conflicts = Vec::new();
        let mut older = Vec::new();
        let mut clean = Vec::new();
        if in_draft {
            let chosen = self.chosen.get();
            for path in &pending.conflicts {
                let live = side(id, path, At::Live).await?;
                let theirs = side(id, path, At::Base).await?;
                let old = model::old_base(&live, change(path));
                let choice = if open_conflicts.contains(path) {
                    Choice::Open
                } else {
                    chosen
                        .iter()
                        .find(|(p, _)| p == path)
                        .map_or(Choice::Resolved, |(_, c)| *c)
                };
                conflicts.push(Conflict {
                    path: path.clone(),
                    ours_patch: change(path).and_then(|f| f.patch.clone()),
                    theirs_patch: old.as_ref().and_then(|old| model::side_patch(old, &theirs)),
                    live,
                    theirs,
                    choice,
                });
            }
            let draft_diff = api::diff(id, At::Live, At::Draft).await?.files;
            let older_chosen = self.older_chosen.get();
            for path in &pending.older_versions {
                let in_diff = draft_diff.iter().find(|f| &f.path == path);
                let choice = match in_diff {
                    None => OlderChoice::KeepLive,
                    Some(_) => older_chosen
                        .iter()
                        .find(|(p, _)| p == path)
                        .map_or(OlderChoice::Unchecked, |(_, c)| *c),
                };
                older.push(Older {
                    path: path.clone(),
                    live: side(id, path, At::Live).await?,
                    older: side(id, path, At::Base).await?,
                    patch: in_diff.and_then(|f| f.patch.clone()),
                    choice,
                });
            }
            clean = draft_diff
                .into_iter()
                .filter(|f| {
                    !pending.conflicts.contains(&f.path)
                        && !pending.older_versions.contains(&f.path)
                })
                .collect();
        }
        self.in_draft.set(in_draft);
        self.conflicts.set(conflicts);
        self.older.set(older);
        self.clean.set(clean);
        self.pending.set(Some(pending));
        Ok(())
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

    /// Conflicts still without a side, and older versions not yet checked.
    fn left(self) -> (usize, usize) {
        let open = self
            .conflicts
            .with(|c| c.iter().filter(|c| c.choice == Choice::Open).count());
        let unchecked = self.older.with(|o| {
            o.iter()
                .filter(|o| o.choice == OlderChoice::Unchecked)
                .count()
        });
        (open, unchecked)
    }
}

/// `path` as of `at`: its text, absent, or not text.
async fn side(id: &str, path: &str, at: At) -> Result<Side, ThemeError> {
    match api::read_file(id, path, at).await {
        Ok(file) if file.is_text() => Ok(Side::Text(file.content)),
        Ok(_) => Ok(Side::Binary),
        Err(e) if e.status == Some(404) => Ok(Side::Absent),
        Err(e) => Err(e),
    }
}
