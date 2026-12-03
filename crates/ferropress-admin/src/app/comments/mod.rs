//! The Comments screen (`View::Comments`, Editor+): the four moderation queues
//! (pending, approved, spam, trash), each paged newest first, with one row per comment
//! and the actions its status allows.
//!
//! Every action goes straight to the server. Its answer moves the comment out of the
//! queue being shown, so after each one the page and the per-status counts are fetched
//! again; the counts also feed the nav's pending badge, which is refreshed on sign-in
//! (see `nav_bar`) and whenever the screen fetches.
//!
//! Design: `design/comments-mockup.html`. Pure logic (actions per status, paging,
//! labels) lives in [`model`]; the markup in [`view`].

mod model;
mod view;

use rinch::prelude::*;
use wasm_bindgen_futures::spawn_local;

use super::{AuthCtx, Load, View, api, confirm};
use api::{CommentCounts, CommentRow, CommentStatus};
use model::{PER_PAGE, RowAction, action_verb, clamp_page};

pub(super) use view::comments_view;

/// The screen's state. All signals, so it is `Copy`.
#[derive(Clone, Copy)]
pub(super) struct CommentsScreen {
    load: Signal<Load>,
    /// Bumped per page fetch, so a slow answer that a newer one overtook is dropped.
    generation: Signal<u64>,
    /// Bumped per counts fetch (the nav's own refresh), for the same reason.
    counts_generation: Signal<u64>,
    /// The queue being shown.
    status: Signal<CommentStatus>,
    /// 1-based.
    page: Signal<usize>,
    rows: Signal<Vec<CommentRow>>,
    /// Rows in the shown queue, across every page.
    total: Signal<usize>,
    /// Per-status counts; `pending` is the nav badge.
    pub(super) counts: Signal<CommentCounts>,
    /// The comment whose action is in flight; further actions wait for it.
    busy: Signal<Option<u64>>,
    notice: Signal<String>,
    view: Signal<View>,
    auth: AuthCtx,
}

impl CommentsScreen {
    pub(super) fn new(notice: Signal<String>, view: Signal<View>, auth: AuthCtx) -> Self {
        CommentsScreen {
            load: Signal::new(Load::Loading),
            generation: Signal::new(0),
            counts_generation: Signal::new(0),
            status: Signal::new(CommentStatus::Pending),
            page: Signal::new(1),
            rows: Signal::new(Vec::new()),
            total: Signal::new(0),
            counts: Signal::new(CommentCounts::default()),
            busy: Signal::new(None),
            notice,
            view,
            auth,
        }
    }

    /// Show the screen on the pending queue, freshly fetched.
    pub(super) fn open(self) {
        self.notice.set(String::new());
        self.view.set(View::Comments);
        self.status.set(CommentStatus::Pending);
        self.page.set(1);
        self.rows.set(Vec::new());
        self.load.set(Load::Loading);
        self.reload();
    }

    /// Fetch just the counts (the nav badge), when the screen is not doing it anyway.
    pub(super) fn refresh_counts(self) {
        self.counts_generation.update(|g| *g += 1);
        let generation = self.counts_generation.get();
        spawn_local(async move {
            let result = api::comment_counts().await;
            if !self.counts.is_alive() || self.counts_generation.get() != generation {
                return;
            }
            match result {
                Ok(counts) => self.counts.set(counts),
                Err(api::ApiError::Unauthorized) => self.auth.session_expired(),
                // A badge that can't be fetched is left as it was; the screen itself
                // reports errors when opened.
                Err(api::ApiError::Message(_)) => {}
            }
        });
    }

    /// Forget the counts (signed out, or a role that may not moderate).
    pub(super) fn clear_counts(self) {
        self.counts_generation.update(|g| *g += 1);
        self.counts.set(CommentCounts::default());
    }

    /// Show another queue, from its first page.
    fn select(self, status: CommentStatus) {
        if self.status.get() == status {
            return;
        }
        self.notice.set(String::new());
        self.status.set(status);
        self.page.set(1);
        self.rows.set(Vec::new());
        self.load.set(Load::Loading);
        self.reload();
    }

    /// Show page `page` of the current queue.
    fn go_to_page(self, page: usize) {
        self.page.set(page.max(1));
        self.reload();
    }

    /// Fetch the shown page (and, with it, the counts). When the page no longer exists
    /// (an action emptied the last one), fetch the last page that does.
    fn reload(self) {
        self.generation.update(|g| *g += 1);
        let generation = self.generation.get();
        // The list answer carries the counts, so a counts-only fetch in flight is
        // superseded by this one.
        self.counts_generation.update(|g| *g += 1);
        let status = self.status.get();
        let page = self.page.get();
        spawn_local(async move {
            let result = api::list_comments(status, page, PER_PAGE).await;
            if !self.load.is_alive() || self.generation.get() != generation {
                return;
            }
            match result {
                Ok(answer) => {
                    self.counts.set(answer.counts);
                    let fits = clamp_page(page, answer.total);
                    if fits != page {
                        self.page.set(fits);
                        self.reload();
                        return;
                    }
                    self.total.set(answer.total);
                    self.rows.set(answer.comments);
                    self.load.set(Load::Ready);
                }
                Err(api::ApiError::Unauthorized) => self.auth.session_expired(),
                Err(api::ApiError::Message(e)) => {
                    self.load.set(Load::Error);
                    if self.view.get() == View::Comments {
                        self.notice.set(e);
                    }
                }
            }
        });
    }

    /// Run `action` on comment `id`, then refetch the page and counts whatever the
    /// answer: on success the comment has left this queue, and on a refusal (another
    /// moderator moved it first) the refetch shows where things stand.
    fn act(self, id: u64, action: RowAction) {
        if self.busy.get().is_some() {
            return;
        }
        if action == RowAction::Delete
            && !confirm("Delete this comment permanently? This can't be undone.")
        {
            return;
        }
        self.busy.set(Some(id));
        self.notice.set(String::new());
        spawn_local(async move {
            let result = match action {
                RowAction::Moderate(a) => api::moderate_comment(id, a).await.map(|_| ()),
                RowAction::Delete => api::delete_comment(id).await,
            };
            if !self.busy.is_alive() {
                return;
            }
            self.busy.set(None);
            match result {
                Ok(()) => {}
                Err(api::ApiError::Unauthorized) => {
                    self.auth.session_expired();
                    return;
                }
                Err(api::ApiError::Message(e)) => {
                    self.notice.set(format!("{}: {e}", action_verb(action)));
                }
            }
            self.reload();
        });
    }
}
