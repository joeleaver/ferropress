//! History (`#themes/<id>/history`): the theme's numbered revisions, newest
//! first, filtered by source; tick two to compare them, open one's files
//! read-only (and copy a file into the draft), revert to one, or fork one into
//! a new theme. Above the timeline, the theme's lineage across forks. A deleted
//! theme's history opens from the deleted themes list, read only ([`access`]).
//!
//! Design: `docs/design/mockups/theme-editing/history.html` and `fork.html`.
//! The rules are in [`super::timeline`]; the markup in [`view`], the lineage
//! panel in [`lineage`], the compare panel in [`compare`], the file viewer in
//! [`viewer`] and the revert dialog in [`revert`]. The fork dialog is shared
//! with the list ([`super::fork`]).

mod access;
mod compare;
mod lineage;
mod revert;
mod view;
mod viewer;

use rinch::prelude::*;
use rinch_code_editor::{EditorDocument, EditorHandle};
use wasm_bindgen_futures::spawn_local;

use super::super::Load;
use super::fork::{ForkFrom, ForkState};
use super::shared::Ctx;
use crate::api::themes::{
    self as api, At, FileDiff, Lineage, PendingDeploy, Rev, Side, ThemeErrorKind, TimelineTheme,
};
use access::Access;
pub(super) use revert::RevertDialog;
pub(super) use view::history_view;
pub(super) use viewer::Viewer;

/// Revisions read per page.
const PAGE: usize = 50;

/// The compare panel: the two sides (either possibly another theme's revision)
/// and the files that differ.
#[derive(Clone, Debug, PartialEq)]
struct Comparison {
    from: Side,
    to: Side,
    files: Vec<FileDiff>,
}

/// History's state. All signals, so it is `Copy`.
#[derive(Clone, Copy)]
pub(super) struct HistoryState {
    theme: Signal<String>,
    load: Signal<Load>,
    error: Signal<String>,
    info: Signal<TimelineTheme>,
    pending: Signal<Option<PendingDeploy>>,
    revisions: Signal<Vec<Rev>>,
    /// More revisions are older than the last one shown.
    more: Signal<bool>,
    loading_more: Signal<bool>,
    /// The source filter (`None`: all).
    source: Signal<Option<&'static str>>,
    /// Rows ticked for a compare.
    picked: Signal<Vec<u64>>,
    comparison: Signal<Option<Comparison>>,
    comparing: Signal<bool>,
    /// The compare panel lays diffs out side by side (else unified). Kept across
    /// comparisons, as a person's choice of layout.
    side_by_side: Signal<bool>,
    viewer: Signal<Option<Viewer>>,
    /// The viewer's open file, and the read-only editor showing it.
    view_doc: Signal<Option<EditorDocument>>,
    view_handle: Signal<EditorHandle>,
    revert: Signal<Option<RevertDialog>>,
    /// What the last revert did (the banner over the timeline).
    done: Signal<String>,
    /// A refused action's message, over the timeline.
    notice: Signal<String>,
    /// Where the theme came from and what was forked from it (`None` until read,
    /// or if it didn't load: the panel is left out, the timeline still works).
    lineage: Signal<Option<Lineage>>,
    fork: ForkState,
    ctx: Ctx,
}

impl HistoryState {
    pub(super) fn new(ctx: Ctx) -> Self {
        HistoryState {
            theme: Signal::new(String::new()),
            load: Signal::new(Load::Loading),
            error: Signal::new(String::new()),
            info: Signal::new(TimelineTheme::default()),
            pending: Signal::new(None),
            revisions: Signal::new(Vec::new()),
            more: Signal::new(false),
            loading_more: Signal::new(false),
            source: Signal::new(None),
            picked: Signal::new(Vec::new()),
            comparison: Signal::new(None),
            side_by_side: Signal::new(false),
            comparing: Signal::new(false),
            viewer: Signal::new(None),
            view_doc: Signal::new(None),
            view_handle: Signal::new(EditorHandle::new()),
            revert: Signal::new(None),
            done: Signal::new(String::new()),
            notice: Signal::new(String::new()),
            lineage: Signal::new(None),
            fork: ForkState::new(ctx),
            ctx,
        }
    }

    /// Show theme `id`'s history from the newest revision.
    pub(super) fn open(self, id: String) {
        if self.theme.get() != id {
            self.done.set(String::new());
        }
        self.theme.set(id);
        self.picked.set(Vec::new());
        self.comparison.set(None);
        self.viewer.set(None);
        // The viewer's document goes with it, so no later screen can mount an editor
        // on a document an earlier one still shows.
        self.view_doc.set(None);
        self.revert.set(None);
        self.fork.close();
        self.lineage.set(None);
        self.notice.set(String::new());
        // A read still in flight from an earlier visit answers into an older
        // generation and is dropped, so nothing would clear its flag.
        self.loading_more.set(false);
        self.comparing.set(false);
        self.reload();
    }

    fn id(self) -> String {
        self.theme.get()
    }

    /// Read the first page again (after a filter change or a revert), and the
    /// theme's summary (the revert dialog reads its newest files). A theme the
    /// list doesn't have may be a deleted one, whose timeline still answers,
    /// marked deleted: it is then shown read only.
    fn reload(self) {
        self.load.set(Load::Loading);
        let id = self.id();
        let source = self.source.get();
        let generation = self.ctx.now();
        spawn_local(async move {
            let summary = self.ctx.fetch_summary(&id).await;
            if !self.ctx.current(generation) {
                return;
            }
            // Not in the list: kept to show if the theme isn't a deleted one either.
            let unlisted = match summary {
                Ok(_) => None,
                Err(e) if e.kind == ThemeErrorKind::NotFound => Some(e),
                Err(e) => return self.failed(&e),
            };
            let result = api::list_revisions(&id, PAGE, None, source).await;
            if !self.ctx.current(generation) {
                return;
            }
            match (result, unlisted) {
                (Ok(page), Some(e)) if page.theme.deleted_at.is_none() => return self.failed(&e),
                (Err(e), _) if e.is_unauthorized() => return self.failed(&e),
                (Err(_), Some(e)) => return self.failed(&e),
                (Ok(page), _) => {
                    self.ctx
                        .deleted
                        .set(page.theme.deleted_at.map(|_| page.theme.name.clone()));
                    self.more.set(page.revisions.len() == PAGE);
                    self.info.set(page.theme);
                    self.pending.set(page.pending_deploy);
                    self.revisions.set(page.revisions);
                    self.load.set(Load::Ready);
                }
                (Err(e), None) => return self.failed(&e),
            }
            // The lineage is extra: if it doesn't load, the panel is left out.
            let lineage = api::lineage(&id).await;
            if self.ctx.current(generation) {
                self.lineage.set(lineage.ok());
            }
        });
    }

    fn failed(self, error: &api::ThemeError) {
        if let Some(message) = self.ctx.failed(error) {
            self.error.set(message);
            self.load.set(Load::Error);
        }
    }

    /// Read the next page: the revisions older than the last one shown.
    fn load_more(self) {
        let Some(oldest) = self.revisions.with(|r| r.last().map(|r| r.number)) else {
            return;
        };
        if self.loading_more.get() {
            return;
        }
        self.loading_more.set(true);
        let id = self.id();
        let source = self.source.get();
        let generation = self.ctx.now();
        spawn_local(async move {
            let result = api::list_revisions(&id, PAGE, Some(oldest), source).await;
            if !self.ctx.current(generation) {
                return;
            }
            self.loading_more.set(false);
            match result {
                Ok(page) => {
                    self.more.set(page.revisions.len() == PAGE);
                    self.revisions.update(|r| r.extend(page.revisions));
                }
                Err(e) => {
                    if let Some(message) = self.ctx.failed(&e) {
                        self.notice.set(message);
                    }
                }
            }
        });
    }

    /// Show only revisions from `source` (`None`: all).
    fn filter(self, source: Option<&'static str>) {
        if self.source.get() != source {
            self.source.set(source);
            self.picked.set(Vec::new());
            self.reload();
        }
    }

    /// Compare two states of the theme, or one with another theme's revision.
    fn compare(self, from: Side, to: Side) {
        self.viewer.set(None);
        self.comparing.set(true);
        self.comparison.set(None);
        self.notice.set(String::new());
        let id = self.id();
        let generation = self.ctx.now();
        spawn_local(async move {
            let result = api::diff_sides(&id, &from, &to).await;
            if !self.ctx.current(generation) {
                return;
            }
            self.comparing.set(false);
            match result {
                Ok(diff) => self.comparison.set(Some(Comparison {
                    from,
                    to,
                    files: diff.files,
                })),
                Err(e) => {
                    if let Some(message) = self.ctx.failed(&e) {
                        self.notice.set(message);
                    }
                }
            }
        });
    }

    /// Tick or untick row `n`; two ticked rows are compared at once.
    fn toggle(self, n: u64) {
        self.picked.update(|p| super::timeline::toggle_pick(p, n));
        if let Some((a, b)) = super::timeline::compare_pair(&self.picked.get()) {
            self.compare(At::Revision(a).into(), At::Revision(b).into());
        }
    }

    /// Close the compare panel and untick the rows.
    fn clear_compare(self) {
        self.comparison.set(None);
        self.picked.set(Vec::new());
    }

    /// Open the fork dialog for revision `rev` of this theme.
    fn open_fork(self, rev: &Rev) {
        self.fork.open(
            self.id(),
            self.ctx.theme_name(),
            ForkFrom::Revision {
                number: rev.number,
                message: rev.message.clone(),
            },
        );
    }

    /// The live revision's number (0 before the first; for a deleted theme, the
    /// one it served when it was deleted).
    fn live(self) -> u64 {
        self.info.with(|t| t.live)
    }

    /// Whether the history can be acted on, or only read (a deleted theme).
    fn access(self) -> Access {
        self.info.with(Access::of)
    }
}
