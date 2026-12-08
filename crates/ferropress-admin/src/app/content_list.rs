//! The List view: the Posts or Pages table, whichever [`EntityKind`] is
//! showing, plus how each list is loaded and opened. The Page list doubles as
//! the editor's Parent picker, and the theme's page templates load with it for
//! the editor's Template picker. The table itself is `content_table`.

use rinch::prelude::*;
use wasm_bindgen_futures::spawn_local;

use super::content_trash::{Trash, load_trash};
use super::{AuthCtx, Load, TermsCtx, View, api, load_vocab};
use crate::api::PostSummary;

/// Which content type the shared List + Editor views are working on. Posts are flat
/// (slug-addressed); Pages are hierarchical (nested `/parent/child` permalinks, a
/// `parent`/`menu_order`/`template`). The two share the same editor machinery (the
/// rinch editor, title/slug/status/featured signals, the toolbar); Pages just add the
/// hierarchy meta controls and hit the `/admin/api/pages` endpoints. A `Signal<EntityKind>`
/// (Copy) selects which — every List/Editor branch and dispatch reads it.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum EntityKind {
    Post,
    Page,
}

/// Fetch the post list into `posts`, tracking `state`, and what is in the post
/// trash into `trash`. A 401 routes back to login (an expired session), NOT a
/// false "galley unavailable" outage.
pub(super) fn load_posts(
    posts: Signal<Vec<PostSummary>>,
    state: Signal<Load>,
    trash: Trash,
    auth: AuthCtx,
) {
    state.set(Load::Loading);
    load_trash(trash, EntityKind::Post, auth);
    spawn_local(async move {
        match api::list_posts().await {
            Ok(list) => {
                posts.set(list);
                state.set(Load::Ready);
            }
            Err(api::ApiError::Unauthorized) => auth.session_expired(),
            Err(api::ApiError::Message(_)) => state.set(Load::Error),
        }
    });
}

/// Fetch the page list into `pages`, tracking `state`, and the page trash into
/// `trash`. A 401 routes back to login (an expired session), NOT a false outage.
/// Mirrors [`load_posts`].
pub(super) fn load_pages(
    pages: Signal<Vec<api::PageSummary>>,
    state: Signal<Load>,
    trash: Trash,
    auth: AuthCtx,
) {
    state.set(Load::Loading);
    load_trash(trash, EntityKind::Page, auth);
    spawn_local(async move {
        match api::list_pages().await {
            Ok(list) => {
                pages.set(list);
                state.set(Load::Ready);
            }
            Err(api::ApiError::Unauthorized) => auth.session_expired(),
            Err(api::ApiError::Message(_)) => state.set(Load::Error),
        }
    });
}

/// Fetch the theme's page templates into `templates` for the editor's Template picker.
/// Best-effort and idempotent: skips the fetch when already loaded (theme metadata is
/// ~static), routes a 401 to login, and on any other failure leaves the list empty (the
/// picker offers only what loaded; a save then defaults the template) rather than
/// blocking the page list.
fn load_templates(templates: Signal<Vec<api::TemplateOption>>, auth: AuthCtx) {
    if !templates.get().is_empty() {
        return;
    }
    spawn_local(async move {
        match api::list_templates().await {
            Ok(list) => templates.set(list),
            Err(api::ApiError::Unauthorized) => auth.session_expired(),
            Err(api::ApiError::Message(_)) => {}
        }
    });
}

/// Switch the List view to the POSTS galley and (re)load it. An old trash notice
/// belongs to where it was raised, so it goes.
#[allow(clippy::too_many_arguments)]
pub(super) fn open_posts_list(
    kind: Signal<EntityKind>,
    posts: Signal<Vec<PostSummary>>,
    state: Signal<Load>,
    trash: Trash,
    terms: TermsCtx,
    notice: Signal<String>,
    view: Signal<View>,
    auth: AuthCtx,
) {
    notice.set(String::new());
    trash.flash.set(None);
    kind.set(EntityKind::Post);
    view.set(View::List);
    load_posts(posts, state, trash, auth);
    // Q2: pre-warm the shared vocabulary from the Posts galley too (idempotent —
    // `open_post`/`new_post` already guarantee it's loaded by the time a panel
    // could render, so this is a head start, not a correctness requirement).
    load_vocab(terms, auth);
}

/// Switch the List view to the PAGES galley and (re)load it, plus the theme's page
/// templates (so the editor's Template picker is ready when a page is opened).
#[allow(clippy::too_many_arguments)]
pub(super) fn open_pages_list(
    kind: Signal<EntityKind>,
    pages: Signal<Vec<api::PageSummary>>,
    state: Signal<Load>,
    trash: Trash,
    templates: Signal<Vec<api::TemplateOption>>,
    notice: Signal<String>,
    view: Signal<View>,
    auth: AuthCtx,
) {
    notice.set(String::new());
    trash.flash.set(None);
    kind.set(EntityKind::Page);
    view.set(View::List);
    load_pages(pages, state, trash, auth);
    load_templates(templates, auth);
}
