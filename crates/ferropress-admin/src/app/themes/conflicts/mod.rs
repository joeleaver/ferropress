//! Conflicts (`#themes/<id>/conflicts`): a deploy whose new files clash with
//! live edits waits here. Bring the new files into the draft (a rebase), give
//! each conflicted file a side, check the files the deploy takes back to an
//! older version, then validate and publish.
//!
//! Design: `docs/design/mockups/theme-editing/conflicts.html` and, for the
//! proposed merge under a text conflict's panes, `conflicts-merge.html`. The pure
//! rules are in [`model`] and [`merge_view`], loading here, the actions in
//! [`actions`], the markup in [`view`], [`rows`], [`panes`] (each conflict's base,
//! ours and theirs side by side, aligned by [`super::three_way`]) and [`merged`].
//!
//! The summary's `draft.base` says whether the draft sits on the deploy's files
//! yet. Once it does, the `conflicts` route gives every conflicted file with its
//! three versions, how the draft resolved it (the draft keeps a resolved
//! conflict's sides until it publishes, so a side can be changed again, the
//! draft's own version included) and the server's proposed line merge.

mod actions;
mod merge_view;
mod merged;
mod model;
mod panes;
mod rows;
mod view;

use rinch::prelude::*;
use wasm_bindgen_futures::spawn_local;

use super::super::Load;
use super::editor::EditorState;
use super::shared::Ctx;
use crate::api::themes::{
    self as api, At, FileDiff, Issue, MergedProposal, PendingSummary, ThemeError,
};
use model::Side;
pub(super) use view::conflicts_view;

/// How a conflicted file stands in the draft.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Choice {
    /// Still to choose (the draft keeps ours, its own version, meanwhile).
    Open,
    Ours,
    Theirs,
    /// The draft holds a file written by hand (or the proposed merge).
    Edited,
    /// Not a conflict the draft holds (its rebase settled it): the routes don't
    /// say how.
    Resolved,
}

impl Choice {
    /// How the `conflicts` route says the draft resolved a file, open or not.
    fn of(open: bool, resolved: Option<&str>) -> Choice {
        match (open, resolved) {
            (true, _) => Choice::Open,
            (false, Some("ours")) => Choice::Ours,
            (false, Some("theirs")) => Choice::Theirs,
            (false, Some(_)) => Choice::Edited,
            (false, None) => Choice::Resolved,
        }
    }
}

/// One conflicted file: the version both sides started from, ours (the draft's
/// version when the new files came in, for a conflict the draft holds; live's,
/// for the deploy's), and the new files' version.
#[derive(Clone, Debug, PartialEq)]
struct Conflict {
    path: String,
    /// Ours is the draft's version (else live's).
    ours_is_draft: bool,
    base: Side,
    ours: Side,
    theirs: Side,
    choice: Choice,
    /// The draft keeps this conflict's sides: resolving it again picks a side
    /// exactly (else a change of side writes it).
    kept: bool,
    /// The server's proposed line merge, for a text file both sides have.
    merged: Option<MergedProposal>,
    /// The text the draft holds for a conflict it resolved as edited (a merge saved
    /// earlier, or a hand edit): where editing the merge carries on from.
    edited: Option<String>,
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
    /// The choices made on older versions this visit (the routes keep nothing
    /// about them).
    older_chosen: Signal<Vec<(String, OlderChoice)>>,
    /// The merge being edited: its path and its text so far.
    merging: Signal<Option<(String, String)>>,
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
            older_chosen: Signal::new(Vec::new()),
            merging: Signal::new(None),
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
            self.older_chosen.set(Vec::new());
        }
        self.merging.set(None);
        self.theme.set(id);
        self.notice.set(String::new());
        self.rebase_error.set(String::new());
        // An action still in flight from an earlier visit answers into an older
        // generation and is dropped, so nothing would clear its flag.
        self.busy.set(false);
        self.validating.set(false);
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
        let in_draft = summary.draft.is_some() && !summary.deploy_outside_draft();
        let mut conflicts = Vec::new();
        let mut older = Vec::new();
        let mut clean = Vec::new();
        if in_draft {
            // Every conflict listed here is the deploy's: bringing the new files in merges
            // the draft onto them, which measures each conflict again against those files
            // (an `edits_only` revert's included), and a revert can't go into a draft
            // that exists. So theirs is always the new files' version.
            for file in api::conflicts(id).await? {
                let open = open_conflicts.contains(&file.path);
                let ours_is_draft = file.origin == "draft";
                let choice = Choice::of(open, file.resolved.as_deref());
                let kept = ours_is_draft && (open || file.resolved.is_some());
                let edited = match (choice, kept, &file.merged) {
                    (Choice::Edited, true, Some(_)) => match side(id, &file.path, At::Draft).await?
                    {
                        Side::Text(text) => Some(text),
                        _ => None,
                    },
                    _ => None,
                };
                conflicts.push(Conflict {
                    choice,
                    kept,
                    edited,
                    ours_is_draft,
                    base: Side::of(file.base),
                    ours: Side::of(file.ours),
                    theirs: Side::of(file.theirs),
                    merged: file.merged,
                    path: file.path,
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
                    !conflicts.iter().any(|c: &Conflict| c.path == f.path)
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
        Ok(file) => Ok(Side::of(Some(file))),
        Err(e) if e.status == Some(404) => Ok(Side::Absent),
        Err(e) => Err(e),
    }
}
