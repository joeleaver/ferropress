//! The Home screen (`View::Home`), where the admin lands after sign-in
//! (`design/revamp/layout.html`): the drafts to keep writing, what is scheduled,
//! the comments waiting for moderation (Editor+), a Quick draft, and a summary
//! of the site.
//!
//! Everything on it comes from the APIs the other screens use (the posts and
//! pages lists, the comment queue, post create), so it shows nothing the server
//! doesn't know and offers nothing an agent can't also do over MCP. The pure
//! parts are [`home_model`](super::home_model); the markup is [`home_view`](super::home_view).

use rinch::prelude::*;
use wasm_bindgen_futures::spawn_local;

use super::comments::CommentsScreen;
use super::content_list::{EntityKind, open_posts_list};
use super::content_rows::StatusTab;
use super::home_model::{quick_draft_problem, quick_draft_request};
use super::post_editor::{new_post, open_post};
use super::{AuthCtx, EditorCtx, Load, TermsCtx, View, api, is_editor_plus};
use crate::api::{CommentAction, CommentRow, CommentStatus, PostSummary, UserDto};

/// How many pending comments Home shows.
const PENDING_SHOWN: usize = 3;

/// The Posts list's shared signals, so Home can open it (on a tab of its choice).
#[derive(Clone, Copy)]
pub(super) struct ListCtx {
    pub(super) posts: Signal<Vec<PostSummary>>,
    pub(super) state: Signal<Load>,
    /// The list's status tab, per kind (see `content_table`).
    pub(super) tab: Signal<(EntityKind, StatusTab)>,
    pub(super) terms: TermsCtx,
}

impl ListCtx {
    /// Clear the status tab, so the list opens on All (for either kind: a tab
    /// stored for one kind reads as All for the other).
    pub(super) fn show_all(self) {
        self.tab.set((EntityKind::Post, StatusTab::All));
    }
}

/// The Quick draft form.
#[derive(Clone, Copy)]
pub(super) struct QuickDraft {
    pub(super) title: Signal<String>,
    pub(super) body: Signal<String>,
    pub(super) busy: Signal<bool>,
    /// What went wrong with the last save, or why it can't be saved yet.
    pub(super) problem: Signal<String>,
    /// The draft just saved (its id), for the "Edit it" link.
    pub(super) saved: Signal<Option<u64>>,
}

/// The screen's state. All signals, so it is `Copy`.
#[derive(Clone, Copy)]
pub(super) struct HomeScreen {
    pub(super) load: Signal<Load>,
    /// Home's own copy of the posts list (drafts, scheduled, counts).
    pub(super) posts: Signal<Vec<PostSummary>>,
    /// Published pages, once loaded.
    pub(super) pages_published: Signal<Option<usize>>,
    /// The first pending comments (Editor+ only).
    pub(super) pending: Signal<Vec<CommentRow>>,
    /// The comment whose approval is in flight.
    pub(super) approving: Signal<Option<u64>>,
    /// Bumped per load, so an answer a newer load overtook is dropped.
    generation: Signal<u64>,
    pub(super) quick: QuickDraft,
    pub(super) comments: CommentsScreen,
    pub(super) editor: EditorCtx,
    pub(super) list: ListCtx,
    pub(super) me_user: Signal<Option<UserDto>>,
    pub(super) view: Signal<View>,
    auth: AuthCtx,
}

impl HomeScreen {
    pub(super) fn new(
        editor: EditorCtx,
        list: ListCtx,
        comments: CommentsScreen,
        me_user: Signal<Option<UserDto>>,
        view: Signal<View>,
        auth: AuthCtx,
    ) -> Self {
        HomeScreen {
            load: Signal::new(Load::Loading),
            posts: Signal::new(Vec::new()),
            pages_published: Signal::new(None),
            pending: Signal::new(Vec::new()),
            approving: Signal::new(None),
            generation: Signal::new(0),
            quick: QuickDraft {
                title: Signal::new(String::new()),
                body: Signal::new(String::new()),
                busy: Signal::new(false),
                problem: Signal::new(String::new()),
                saved: Signal::new(None),
            },
            comments,
            editor,
            list,
            me_user,
            view,
            auth,
        }
    }

    /// Land on Home after boot or a sign-in: forget everything a previous
    /// session in this tab left (its posts, comments and an unsaved quick draft
    /// are another user's), then open.
    pub(super) fn sign_in(self) {
        self.posts.set(Vec::new());
        self.pages_published.set(None);
        self.pending.set(Vec::new());
        self.approving.set(None);
        let q = self.quick;
        q.title.set(String::new());
        q.body.set(String::new());
        q.problem.set(String::new());
        q.saved.set(None);
        self.open();
    }

    /// Show Home and fetch what it shows.
    pub(super) fn open(self) {
        self.editor.notice.set(String::new());
        self.view.set(View::Home);
        self.reload();
    }

    /// Whether the signed-in user moderates comments (Editor+).
    pub(super) fn moderates(self) -> bool {
        is_editor_plus(&self.me_user.get())
    }

    fn current(self, generation: u64) -> bool {
        self.posts.is_alive() && self.generation.get() == generation
    }

    /// Fetch the posts, the pages and (for a moderator) the pending comments.
    fn reload(self) {
        self.generation.update(|g| *g += 1);
        let generation = self.generation.get();
        self.load.set(Load::Loading);
        spawn_local(async move {
            let result = api::list_posts().await;
            if !self.current(generation) {
                return;
            }
            match result {
                Ok(posts) => {
                    self.posts.set(posts);
                    self.load.set(Load::Ready);
                }
                Err(api::ApiError::Unauthorized) => self.auth.session_expired(),
                Err(api::ApiError::Message(_)) => self.load.set(Load::Error),
            }
        });
        spawn_local(async move {
            let result = api::list_pages().await;
            if !self.current(generation) {
                return;
            }
            match result {
                Ok(pages) => self.pages_published.set(Some(
                    pages.iter().filter(|p| p.status == "published").count(),
                )),
                Err(api::ApiError::Unauthorized) => self.auth.session_expired(),
                // The summary then counts posts only.
                Err(api::ApiError::Message(_)) => self.pages_published.set(None),
            }
        });
        if self.moderates() {
            self.reload_pending(generation);
        } else {
            self.pending.set(Vec::new());
        }
    }

    fn reload_pending(self, generation: u64) {
        spawn_local(async move {
            let result = api::list_comments(CommentStatus::Pending, 1, PENDING_SHOWN).await;
            if !self.current(generation) {
                return;
            }
            match result {
                Ok(page) => {
                    self.pending.set(page.comments);
                    self.comments.counts.set(page.counts);
                }
                Err(api::ApiError::Unauthorized) => self.auth.session_expired(),
                // The panel then shows nothing waiting; the Comments screen reports
                // the error when opened.
                Err(api::ApiError::Message(_)) => self.pending.set(Vec::new()),
            }
        });
    }

    /// Approve a pending comment, then fetch the queue (and the nav badge) again.
    pub(super) fn approve(self, id: u64) {
        if self.approving.get().is_some() {
            return;
        }
        self.approving.set(Some(id));
        spawn_local(async move {
            let result = api::moderate_comment(id, CommentAction::Approve).await;
            if !self.approving.is_alive() {
                return;
            }
            self.approving.set(None);
            match result {
                Ok(_) => {
                    self.editor.notice.set(String::new());
                    self.reload_pending(self.generation.get());
                    self.comments.refresh_counts();
                }
                Err(api::ApiError::Unauthorized) => self.auth.session_expired(),
                Err(api::ApiError::Message(e)) => self
                    .editor
                    .notice
                    .set(format!("Couldn't approve that comment: {e}")),
            }
        });
    }

    /// Open a post in the editor.
    pub(super) fn open_post(self, id: u64) {
        self.editor.kind.set(EntityKind::Post);
        open_post(id, self.editor);
    }

    /// Start a new post in the editor.
    pub(super) fn new_post(self) {
        self.editor.kind.set(EntityKind::Post);
        new_post(self.editor);
    }

    /// Open the Posts list on `tab`.
    pub(super) fn open_list(self, tab: StatusTab) {
        let ListCtx {
            posts,
            state,
            tab: tab_pick,
            terms,
        } = self.list;
        tab_pick.set((EntityKind::Post, tab));
        open_posts_list(
            self.editor.kind,
            posts,
            state,
            self.editor.trash.trash,
            terms,
            self.editor.notice,
            self.view,
            self.auth,
        );
    }

    /// Save the Quick draft as a new draft post.
    pub(super) fn save_quick_draft(self) {
        let q = self.quick;
        if q.busy.get() {
            return;
        }
        q.saved.set(None);
        let title = q.title.get();
        if let Some(problem) = quick_draft_problem(&title) {
            q.problem.set(problem.to_owned());
            return;
        }
        let request = match quick_draft_request(&title, &q.body.get()) {
            Ok(request) => request,
            Err(problem) => {
                q.problem.set(problem);
                return;
            }
        };
        q.problem.set(String::new());
        q.busy.set(true);
        spawn_local(async move {
            let result = api::create_post(&request).await;
            if !q.busy.is_alive() {
                return;
            }
            q.busy.set(false);
            match result {
                Ok(created) => {
                    q.title.set(String::new());
                    q.body.set(String::new());
                    q.saved.set(Some(created.id));
                    self.reload();
                }
                Err(api::SaveError::Unauthorized) => self.auth.session_expired(),
                Err(api::SaveError::Rejected(r)) => q
                    .problem
                    .set(format!("The draft wasn't saved: {}", r.message)),
            }
        });
    }
}
