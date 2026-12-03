//! The List view (the galley): the Posts or Pages list, whichever
//! [`EntityKind`] is showing, plus how each list is loaded and opened. The
//! Page list doubles as the editor's Parent picker, and the theme's page
//! templates load with it for the editor's Template picker.

use rinch::prelude::*;
use wasm_bindgen_futures::spawn_local;

use super::page_editor::{PageMeta, new_page, open_page};
use super::post_editor::{new_post, open_post};
use super::{AuthCtx, EditorCtx, Load, TermsCtx, View, api, load_vocab};
use crate::api::PostSummary;

/// Which content type the shared List + Editor views are working on. Posts are flat
/// (slug-addressed); Pages are hierarchical (nested `/parent/child` permalinks, a
/// `parent`/`menu_order`/`template`). The two share the same editor machinery (the
/// rinch editor, title/slug/status/featured signals, the toolbar); Pages just add the
/// hierarchy meta controls and hit the `/admin/api/pages` endpoints. A `Signal<EntityKind>`
/// (Copy) selects which — every List/Editor branch and dispatch reads it.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum EntityKind {
    Post,
    Page,
}

/// A galley row's presentation fields, precomputed so the reactive `for` body reads
/// each one exactly once (each `{…}` child moves its value; a shared `post.status`
/// used for both the stamp class and label would double-move).
#[derive(Clone, PartialEq)]
struct RowVm {
    id: u64,
    title: String,
    slug_path: String,
    stamp_class: &'static str,
    stamp_label: String,
    time: String,
    /// Featured-image thumbnail URL, if the post has one.
    featured_url: Option<String>,
}

fn row_vms(posts: &[PostSummary]) -> Vec<RowVm> {
    posts
        .iter()
        .map(|p| RowVm {
            id: p.id,
            title: p.title.clone(),
            slug_path: format!("/{}", p.slug),
            stamp_class: api::status_stamp_class(&p.status),
            stamp_label: api::status_label(&p.status),
            time: api::fmt_relative(p.updated_at),
            featured_url: p.featured_media.as_ref().map(|f| f.url.clone()),
        })
        .collect()
}

/// A page-galley row's presentation fields (mirrors [`RowVm`], plus the tree
/// `indent`). `path_disp` is the full nested permalink; `indent` is an inline
/// `padding-left` derived from the page's depth so nesting reads at a glance.
#[derive(Clone, PartialEq)]
struct PageRowVm {
    id: u64,
    title: String,
    path_disp: String,
    stamp_class: &'static str,
    stamp_label: String,
    time: String,
    featured_url: Option<String>,
    indent: String,
}

fn page_row_vms(pages: &[api::PageSummary]) -> Vec<PageRowVm> {
    pages
        .iter()
        .map(|p| PageRowVm {
            id: p.id,
            title: p.title.clone(),
            path_disp: format!("/{}", p.path),
            stamp_class: api::status_stamp_class(&p.status),
            stamp_label: api::status_label(&p.status),
            time: api::fmt_relative(p.updated_at),
            featured_url: p.featured_media.as_ref().map(|f| f.url.clone()),
            indent: format!("padding-left: {:.2}rem", 0.25 + p.depth as f32 * 1.25),
        })
        .collect()
}

/// The galley-row leading cell (shared by the post and page lists): the featured-image
/// thumbnail when `url` is non-empty, else the registration crosshair. A one-shot
/// choice — a keyed row is rebuilt, not patched, when its data changes.
#[component]
fn RowLead(url: String) -> NodeHandle {
    if url.is_empty() {
        rsx! { span { class: "row__mark", "\u{2295}" } }
    } else {
        rsx! { img { class: "row__thumb", src: url, alt: "" } }
    }
}

/// Fetch the post list into `posts`, tracking `state`. A 401 routes back to login
/// (an expired session), NOT a false "galley unavailable" outage.
pub(super) fn load_posts(posts: Signal<Vec<PostSummary>>, state: Signal<Load>, auth: AuthCtx) {
    state.set(Load::Loading);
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

/// Fetch the page list into `pages`, tracking `state`. A 401 routes back to login (an
/// expired session), NOT a false outage. Mirrors [`load_posts`].
pub(super) fn load_pages(pages: Signal<Vec<api::PageSummary>>, state: Signal<Load>, auth: AuthCtx) {
    state.set(Load::Loading);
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

/// Switch the List view to the POSTS galley and (re)load it.
pub(super) fn open_posts_list(
    kind: Signal<EntityKind>,
    posts: Signal<Vec<PostSummary>>,
    state: Signal<Load>,
    terms: TermsCtx,
    notice: Signal<String>,
    view: Signal<View>,
    auth: AuthCtx,
) {
    notice.set(String::new());
    kind.set(EntityKind::Post);
    view.set(View::List);
    load_posts(posts, state, auth);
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
    templates: Signal<Vec<api::TemplateOption>>,
    notice: Signal<String>,
    view: Signal<View>,
    auth: AuthCtx,
) {
    notice.set(String::new());
    kind.set(EntityKind::Page);
    view.set(View::List);
    load_pages(pages, state, auth);
    load_templates(templates, auth);
}

/// The List view: the masthead with "+ New", then the galley rows of the
/// entity showing. `editor_ctx.kind` picks posts or pages; a row opens its
/// entry in the editor.
#[component]
pub(super) fn content_list_view(
    editor_ctx: EditorCtx,
    page_meta: PageMeta,
    posts: Signal<Vec<PostSummary>>,
    page_list: Signal<Vec<api::PageSummary>>,
    list_state: Signal<Load>,
) -> NodeHandle {
    let EditorCtx { kind, notice, .. } = editor_ctx;
    rsx! {
        div {
            header { class: "masthead",
                div { class: "ruler" }
                div { class: "masthead__bar",
                    span { class: "masthead__here",
                        {move || match kind.get() {
                            EntityKind::Post => "Posts",
                            EntityKind::Page => "Pages",
                        }}
                    }
                    span { class: "masthead__spacer" }
                    button {
                        class: "btn btn--primary",
                        style: "width:auto",
                        onclick: move || match kind.get() {
                            EntityKind::Post => new_post(editor_ctx),
                            EntityKind::Page => new_page(editor_ctx, page_meta),
                        },
                        {move || match kind.get() {
                            EntityKind::Post => "\u{002B} New post",
                            EntityKind::Page => "\u{002B} New page",
                        }}
                    }
                }
            }
            div { class: "wrap",
                div { class: "galley__head",
                    h2 { class: "galley__title",
                        {move || match kind.get() {
                            EntityKind::Post => "Posts",
                            EntityKind::Page => "Pages",
                        }}
                    }
                    span { class: "galley__count",
                        {move || match (list_state.get(), kind.get()) {
                            (Load::Ready, EntityKind::Post) => {
                                format!("{} in the galley", posts.get().len())
                            }
                            (Load::Ready, EntityKind::Page) => {
                                format!("{} in the tree", page_list.get().len())
                            }
                            _ => String::new(),
                        }}
                    }
                }
                if !notice.get().is_empty() {
                    div { class: "galley__state err", {move || notice.get()} }
                }
                if matches!(list_state.get(), Load::Loading) {
                    div { class: "galley__state", "Setting the galley\u{2026}" }
                }
                if matches!(list_state.get(), Load::Error) {
                    div { class: "galley__state err", "The galley is unavailable right now." }
                }
                // Rows for the current entity. The Post galley is flat; the Page
                // galley is the tree — rows indented by `depth`, server-sorted so a
                // parent always precedes its children.
                match kind.get() {
                    EntityKind::Post => div { class: "galley__rows",
                        for row in row_vms(&posts.get()) {
                            button {
                                key: row.id,
                                class: "row",
                                onclick: {
                                    let id = row.id;
                                    move || open_post(id, editor_ctx)
                                },
                                RowLead { url: row.featured_url.clone().unwrap_or_default() }
                                span {
                                    span { class: "row__title", {row.title} }
                                    span { class: "row__slug", {row.slug_path} }
                                }
                                span { class: row.stamp_class, {row.stamp_label} }
                                span { class: "row__time", {row.time} }
                                span { class: "row__edit", "Edit \u{2192}" }
                            }
                        }
                        if matches!(list_state.get(), Load::Ready) && posts.get().is_empty() {
                            div { class: "galley__state", "No posts yet." }
                        }
                    },
                    EntityKind::Page => div { class: "galley__rows",
                        for row in page_row_vms(&page_list.get()) {
                            button {
                                key: row.id,
                                class: "row",
                                // Indent by tree depth (inline, overriding the row's
                                // left padding) so nesting reads at a glance.
                                style: row.indent,
                                onclick: {
                                    let id = row.id;
                                    move || open_page(id, editor_ctx, page_meta)
                                },
                                RowLead { url: row.featured_url.clone().unwrap_or_default() }
                                span {
                                    span { class: "row__title", {row.title} }
                                    span { class: "row__slug", {row.path_disp} }
                                }
                                span { class: row.stamp_class, {row.stamp_label} }
                                span { class: "row__time", {row.time} }
                                span { class: "row__edit", "Edit \u{2192}" }
                            }
                        }
                        if matches!(list_state.get(), Load::Ready) && page_list.get().is_empty() {
                            div { class: "galley__state", "No pages yet." }
                        }
                    },
                }
            }
        }
    }
}
