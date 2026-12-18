//! Page read/list/save/create for the admin editor — the hierarchical counterpart to
//! [`posts`](super::posts). A Page is served at a NESTED permalink built from its ancestor
//! slugs + its own slug, so this handler owns the materialized-`path` bookkeeping the flat Post
//! handler does not need:
//!   * it validates + maintains a page's `parent` (a self-relation), rejecting a self-parent or
//!     a cycle;
//!   * on every create/save it computes the page's full `path` from the parent chain, and on a
//!     rename/re-parent it CASCADES the recomputed path to every descendant and records the
//!     old→new move (cache eviction + a 301 redirect) via [`content_ops`](super::content_ops);
//!   * all hierarchy-mutating writes are serialized under the shared `hierarchy_lock` so two
//!     concurrent re-parents can't race into a cycle or a duplicate path.
//!
//! Authorization, the publish gate, per-author scoping (404-not-403 masking), featured-image
//! reconciliation, and the status ladder are IDENTICAL to posts — the entity-agnostic pieces
//! are reused from [`posts`](super::posts); only the Page-shaped fields and the hierarchy logic
//! are new here. Pages carry no `post_type` and no taxonomy.

use axum::Json;
use axum::extract::{Path, State};
use serde::{Deserialize, Serialize};

use ferropress_core::value::Object;

use super::posts::{FeaturedMediaDto, effective_time};
use super::publish_date::{DateEdit, PublishDateDto};
use ferropress_serve::page_templates::is_offered;

use super::trash::{PurgeResponse, TrashResponse, trashed_at};
use super::{AdminError, AdminJson, AuthedUser};
use crate::AppState;
use crate::fields::{i32_field, str_field};

mod create;
pub(super) mod hierarchy;
mod impact;
mod relations;
pub mod service;

pub use create::{CreateRequest, CreateResponse};
pub use impact::TrashImpact;

pub(super) use relations::author_of;

/// A runaway guard on the descendant cascade: the max number of subtree nodes a single
/// re-parent/rename will recompute. Far above any real page tree; a corrupt tree that somehow
/// exceeds it stops rather than spinning.
const MAX_SUBTREE_NODES: usize = 10_000;

/// One row in the editor's page list. Carries `parent` + `path` + `depth` so the client can
/// render the tree (indent by depth), and `menu_order` for sibling ordering.
#[derive(Serialize)]
pub struct PageSummary {
    pub id: u64,
    pub title: String,
    pub slug: String,
    pub path: String,
    pub status: String,
    pub updated_at: Option<i64>,
    pub menu_order: i32,
    pub parent: Option<u64>,
    /// Ancestor count (0 = top-level), derived from `path` for the tree indent.
    pub depth: u32,
    pub featured_media: Option<FeaturedMediaDto>,
    /// The author's name (display name, else username); `null` when the page has
    /// no author (a CLI-seeded or legacy page).
    pub author: Option<String>,
    /// The publish date (see [`publish_date`](super::publish_date)).
    #[serde(flatten)]
    pub publish: PublishDateDto,
    /// When the page was moved to the trash (epoch millis); `null` unless it is there.
    pub trashed_at: Option<i64>,
    /// What trashing it would leave behind, for the admin's confirm (`is_front_page`,
    /// `is_posts_page`, `live_children`).
    #[serde(flatten)]
    pub trash_impact: TrashImpact,
}

/// One page template the active theme offers (value + label), for the editor's Template
/// `<select>`, the admin API and MCP; see [`ferropress_serve::page_templates`].
pub use ferropress_serve::page_templates::PageTemplateOption as TemplateOption;

/// `GET /admin/api/templates` — see [`service::templates`].
pub async fn templates(
    State(state): State<AppState>,
    who: AuthedUser,
) -> Result<Json<Vec<TemplateOption>>, AdminError> {
    service::templates(&state, &who).map(Json)
}

/// The full page the editor loads (body + hierarchy meta included).
#[derive(Serialize)]
pub struct PageDetail {
    pub id: u64,
    pub title: String,
    pub slug: String,
    pub path: String,
    /// The page's public address, root-relative (`/about/team`).
    pub permalink: String,
    pub status: String,
    /// The author's hand-written summary (plain text); empty when none was written, and
    /// the meta description then uses the start of the body.
    pub excerpt: String,
    /// Whether the entry takes new comments: `false` once its author closed them. An entry
    /// that never had the setting is open (`ferropress_core::comments_open`).
    pub comments_open: bool,
    pub block_tree: serde_json::Value,
    pub updated_at: Option<i64>,
    pub menu_order: i32,
    pub parent: Option<u64>,
    /// The page's template value (`"page-wide"`, `"page-chapter"`), or `None` for the default.
    pub template: Option<String>,
    /// Whether `template` names a template the active theme does not offer (the theme that
    /// declared it was switched away from): the page then renders with the default template.
    /// The value is kept, so switching back restores the layout; a save may keep it unchanged.
    pub template_unavailable: bool,
    pub featured_media: Option<FeaturedMediaDto>,
    /// The publish date (see [`publish_date`](super::publish_date)).
    #[serde(flatten)]
    pub publish: PublishDateDto,
    /// What trashing it would leave behind, for the editor's confirm.
    #[serde(flatten)]
    pub trash_impact: TrashImpact,
}

/// `GET /admin/api/pages` — see [`service::list`].
pub async fn list(
    State(state): State<AppState>,
    who: AuthedUser,
) -> Result<Json<Vec<PageSummary>>, AdminError> {
    service::list(&state, &who).await.map(Json)
}

/// `GET /admin/api/pages/trash` — see [`service::list_trash`].
pub async fn list_trash(
    State(state): State<AppState>,
    who: AuthedUser,
) -> Result<Json<Vec<PageSummary>>, AdminError> {
    service::list_trash(&state, &who).await.map(Json)
}

/// `POST /admin/api/pages/{id}/trash` — see [`service::trash`].
pub async fn trash(
    State(state): State<AppState>,
    who: AuthedUser,
    Path(id): Path<u64>,
) -> Result<Json<TrashResponse>, AdminError> {
    service::trash(&state, &who, id).await.map(Json)
}

/// `POST /admin/api/pages/{id}/restore` — see [`service::restore`].
pub async fn restore(
    State(state): State<AppState>,
    who: AuthedUser,
    Path(id): Path<u64>,
) -> Result<Json<TrashResponse>, AdminError> {
    service::restore(&state, &who, id).await.map(Json)
}

/// `DELETE /admin/api/pages/{id}` — see [`service::delete_permanently`].
pub async fn delete_permanently(
    State(state): State<AppState>,
    who: AuthedUser,
    Path(id): Path<u64>,
) -> Result<Json<PurgeResponse>, AdminError> {
    service::delete_permanently(&state, &who, id)
        .await
        .map(Json)
}

/// `GET /admin/api/pages/{id}` — see [`service::get`].
pub async fn get_one(
    State(state): State<AppState>,
    who: AuthedUser,
    Path(id): Path<u64>,
) -> Result<Json<PageDetail>, AdminError> {
    service::get(&state, &who, id).await.map(Json)
}

/// The editor's save payload for a page.
#[derive(Deserialize)]
pub struct SaveRequest {
    pub title: String,
    /// The page's own path segment. Empty or absent = derive it from `title` (see
    /// [`content_ops::resolve_slug`](super::content_ops::resolve_slug)).
    #[serde(default)]
    pub slug: String,
    pub status: String,
    pub block_tree: serde_json::Value,
    /// The excerpt (see [`PageDetail::excerpt`]). Absent leaves it as it is; `""` clears it.
    #[serde(default)]
    pub excerpt: Option<String>,
    /// Open (`true`) or close (`false`) comments on it (see [`PageDetail::comments_open`]). Absent
    /// leaves the setting as it is.
    #[serde(default)]
    pub comments_open: Option<bool>,
    #[serde(default)]
    pub featured_media: Option<u64>,
    /// The parent page id (hierarchy), or `null`/absent for a top-level page.
    #[serde(default)]
    pub parent: Option<u64>,
    /// The sibling ordering key (default 0).
    #[serde(default)]
    pub menu_order: i32,
    /// The chosen theme template value (e.g. `"page-wide"`), or `null`/`""` for the default.
    /// It must be one the active theme offers, or the value the page already has.
    #[serde(default)]
    pub template: Option<String>,
    /// The publish date: absent keeps it, `null` is "Publish immediately", a site
    /// wall-clock sets it (see [`publish_date`](super::publish_date)).
    #[serde(default)]
    pub publish_date: DateEdit,
}

#[derive(Serialize)]
pub struct SaveResponse {
    pub id: u64,
    /// The slug the content was saved under — the client's own, or the one derived
    /// from the title when it sent none — so the editor shows what was stored.
    pub slug: String,
    pub updated_at: i64,
    /// The recomputed public path (may have moved if the slug/parent changed).
    pub path: String,
    /// The public address it was saved under (see [`PageDetail::permalink`]).
    pub permalink: String,
    /// The status stored: a publish with a future date is `scheduled`.
    pub status: String,
    /// Whether the template value saved is one the active theme does not offer (kept from
    /// before; see [`PageDetail::template_unavailable`]).
    pub template_unavailable: bool,
    #[serde(flatten)]
    pub publish: PublishDateDto,
}

/// `PUT /admin/api/pages/{id}` — see [`service::save`].
pub async fn save(
    State(state): State<AppState>,
    who: AuthedUser,
    Path(id): Path<u64>,
    AdminJson(body): AdminJson<SaveRequest>,
) -> Result<Json<SaveResponse>, AdminError> {
    service::save(&state, &who, id, body).await.map(Json)
}

/// `POST /admin/api/pages` — see [`service::create`].
pub async fn create(
    State(state): State<AppState>,
    who: AuthedUser,
    AdminJson(body): AdminJson<CreateRequest>,
) -> Result<Json<CreateResponse>, AdminError> {
    service::create(&state, &who, body).await.map(Json)
}

// ---- small field + validation helpers --------------------------------------

/// Build a page list-row summary. `depth` is derived from the materialized `path` (the number of
/// `/` separators = ancestor count).
fn summary(
    obj: &Object,
    parent: Option<u64>,
    featured: Option<FeaturedMediaDto>,
    author: Option<String>,
    publish: PublishDateDto,
    trash_impact: TrashImpact,
) -> PageSummary {
    let path = str_field(obj, "path").unwrap_or_default();
    let depth = path.matches('/').count() as u32;
    PageSummary {
        id: obj.id.0,
        title: str_field(obj, "title").unwrap_or_default(),
        slug: str_field(obj, "slug").unwrap_or_default(),
        path,
        status: str_field(obj, "status").unwrap_or_default(),
        updated_at: effective_time(obj),
        menu_order: i32_field(obj, "menu_order"),
        parent,
        depth,
        featured_media: featured,
        author,
        publish,
        trashed_at: trashed_at(obj),
        trash_impact,
    }
}

/// A page's `template` value as `Option` — an empty stored string is the default (None).
fn template_value(obj: &Object) -> Option<String> {
    match str_field(obj, "template") {
        Some(s) if !s.is_empty() => Some(s),
        _ => None,
    }
}

/// Validate a submitted template value against the page templates the active theme offers
/// (`offered`). The empty value (default) is stored as `""`. Any other value must be offered,
/// or be `kept`, the value the page already has: a page whose template the active theme no
/// longer offers can still be saved without losing it. Anything else is a 400 that lists the
/// choices.
fn validate_template(
    offered: &[TemplateOption],
    value: Option<&str>,
    kept: Option<&str>,
) -> Result<String, AdminError> {
    let v = value.unwrap_or("").trim();
    if v.is_empty() {
        return Ok(String::new());
    }
    if offered.iter().any(|o| o.value == v) || kept == Some(v) {
        return Ok(v.to_owned());
    }
    let choices = offered
        .iter()
        .filter(|o| !o.value.is_empty())
        .map(|o| format!("{:?} ({})", o.value, o.label))
        .collect::<Vec<_>>()
        .join(", ");
    Err(AdminError::BadRequest(format!(
        "unknown template {v:?}: the active theme offers \"\" (Default), {choices}"
    )))
}

/// Whether the stored template value `value` is one `offered` does not hold (see
/// [`PageDetail::template_unavailable`]).
fn template_unavailable(offered: &[TemplateOption], value: Option<&str>) -> bool {
    !is_offered(value, offered)
}
