//! Pages.

use serde::{Deserialize, Serialize};
use web_sys::RequestCredentials;

use gloo_net::http::Request;

use super::FeaturedMedia;
use super::{ApiError, NETWORK_ERROR, SaveError, classify, send_save};

// ── pages ────────────────────────────────────────────────────────────────────────
//
// Pages are the hierarchical content type: each is served at a NESTED permalink built
// from its ancestor slugs + its own slug (the materialized `path`). The editor DTOs
// mirror `ferropress-http/src/admin/pages/` and add the hierarchy fields posts lack
// (`path`, `parent`, `menu_order`, `depth`, `template`). Distinct types from the post
// DTOs so the two surfaces can't silently drift.

/// One row of `GET /admin/api/pages` — a page in the tree. `path` is the full
/// materialized permalink; `depth` (ancestor count) drives the list indent; `parent`
/// and `menu_order` are the hierarchy/order keys.
#[derive(Clone, PartialEq, Deserialize)]
pub struct PageSummary {
    pub id: u64,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub slug: String,
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub updated_at: Option<i64>,
    #[serde(default)]
    pub menu_order: i32,
    #[serde(default)]
    pub parent: Option<u64>,
    /// Ancestor count (0 = top-level), for the tree indent.
    #[serde(default)]
    pub depth: u32,
    #[serde(default)]
    pub featured_media: Option<FeaturedMedia>,
    /// The author's name (display name, else username); `None` for an entry
    /// with no author (CLI-seeded or legacy).
    #[serde(default)]
    pub author: Option<String>,
    /// The publish date as a wall-clock in the site's time zone
    /// (`YYYY-MM-DDTHH:MM:SS`): when it went out, or when a scheduled one will.
    #[serde(default)]
    pub publish_date: Option<String>,
    /// When it was moved to the trash (epoch millis); `None` unless it is there.
    #[serde(default)]
    pub trashed_at: Option<i64>,
    /// It is the homepage the site shows now (trashing it brings back the latest posts).
    #[serde(default)]
    pub is_front_page: bool,
    /// It is the posts page the site shows now (trashing it leaves the post listing with no
    /// address).
    #[serde(default)]
    pub is_posts_page: bool,
    /// How many of its child pages are published (they stay live if it is trashed).
    #[serde(default)]
    pub live_children: u32,
}

/// `GET /admin/api/pages/{id}` — a page with its body + hierarchy meta, for the editor.
#[derive(Deserialize)]
pub struct PageDetail {
    pub id: u64,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub slug: String,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub block_tree: serde_json::Value,
    /// The hand-written summary listings and feeds show (empty: none).
    #[serde(default)]
    pub excerpt: String,
    /// Whether it takes new comments. A server from before the setting sends none: open.
    #[serde(default = "super::comments_open_default")]
    pub comments_open: bool,
    /// The root-relative public path (`/parent/child`).
    #[serde(default)]
    pub permalink: String,
    /// When it was last saved (epoch millis).
    #[serde(default)]
    pub updated_at: Option<i64>,
    #[serde(default)]
    pub menu_order: i32,
    #[serde(default)]
    pub parent: Option<u64>,
    /// The chosen theme template value (e.g. `"page-wide"`), or `None` for the default.
    #[serde(default)]
    pub template: Option<String>,
    #[serde(default)]
    pub featured_media: Option<FeaturedMedia>,
    /// The publish date as a wall-clock in the site's time zone
    /// (`YYYY-MM-DDTHH:MM:SS`), or `None` when the entry has none.
    #[serde(default)]
    pub publish_date: Option<String>,
    /// The site time zone `publish_date` is in.
    #[serde(default)]
    pub timezone: String,
    /// It is the homepage the site shows now (trashing it brings back the latest posts).
    #[serde(default)]
    pub is_front_page: bool,
    /// It is the posts page the site shows now (trashing it leaves the post listing with no
    /// address).
    #[serde(default)]
    pub is_posts_page: bool,
    /// How many of its child pages are published (they stay live if it is trashed).
    #[serde(default)]
    pub live_children: u32,
}

/// `PUT /admin/api/pages/{id}` body. Same hierarchy fields as [`CreatePageRequest`];
/// the server recomputes the `path` + cascades to descendants on a slug/parent change.
#[derive(Serialize)]
pub struct SavePageRequest {
    pub title: String,
    pub slug: String,
    pub status: String,
    pub block_tree: serde_json::Value,
    /// The featured image's Media id, or `None` to clear it.
    pub featured_media: Option<u64>,
    /// The parent page id, or `None` for a top-level page.
    pub parent: Option<u64>,
    /// Sibling ordering key.
    pub menu_order: i32,
    /// The theme template value, or `None`/`""` for the default.
    pub template: Option<String>,
    /// The publish date to set (see [`super::DateSend`]); left out of the body when
    /// the author didn't touch the date, so the stored one is kept.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub publish_date: super::DateSend,
    /// The excerpt: `Some("")` clears it; `None` leaves the stored one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub excerpt: Option<String>,
    /// Open (`true`) or close (`false`) comments on it; `None` leaves the setting as it is.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub comments_open: Option<bool>,
}

/// `POST /admin/api/pages` body — create a new page.
#[derive(Serialize)]
pub struct CreatePageRequest {
    pub title: String,
    pub slug: String,
    pub status: String,
    pub block_tree: serde_json::Value,
    pub featured_media: Option<u64>,
    pub parent: Option<u64>,
    pub menu_order: i32,
    pub template: Option<String>,
    /// The publish date to set (see [`super::DateSend`]); left out of the body when
    /// the author didn't touch the date, so the stored one is kept.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub publish_date: super::DateSend,
    /// The excerpt: `Some("")` clears it; `None` leaves the stored one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub excerpt: Option<String>,
    /// Open (`true`) or close (`false`) comments on it; `None` leaves the setting as it is.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub comments_open: Option<bool>,
}

/// One theme page-template option from `GET /admin/api/templates`, for the editor's
/// Template `<select>`. The empty `value` is the default (single) template.
#[derive(Clone, PartialEq, Deserialize)]
pub struct TemplateOption {
    #[serde(default)]
    pub value: String,
    #[serde(default)]
    pub label: String,
}

/// `GET /admin/api/pages` — every non-trashed page this user may edit, in tree order
/// (parent before children, then `menu_order`). A 401 routes back to login.
pub async fn list_pages() -> Result<Vec<PageSummary>, ApiError> {
    let resp = Request::get("/admin/api/pages")
        .credentials(RequestCredentials::SameOrigin)
        .send()
        .await
        .map_err(|_| ApiError::Message(NETWORK_ERROR.to_owned()))?;
    if !resp.ok() {
        return Err(classify(resp).await);
    }
    resp.json::<Vec<PageSummary>>()
        .await
        .map_err(|e| ApiError::Message(e.to_string()))
}

/// `GET /admin/api/pages/{id}` — one page with its body + hierarchy meta.
pub async fn get_page(id: u64) -> Result<PageDetail, ApiError> {
    let resp = Request::get(&format!("/admin/api/pages/{id}"))
        .credentials(RequestCredentials::SameOrigin)
        .send()
        .await
        .map_err(|_| ApiError::Message(NETWORK_ERROR.to_owned()))?;
    if !resp.ok() {
        return Err(classify(resp).await);
    }
    resp.json::<PageDetail>()
        .await
        .map_err(|e| ApiError::Message(e.to_string()))
}

/// `PUT /admin/api/pages/{id}` — persist a page edit; returns the stored slug. On
/// failure the server's message and the field it names (409 path clash, 400 bad
/// slug/status/template/parent, cycle) come back as a [`SaveError::Rejected`]; a 401
/// routes back to login.
pub async fn save_page(id: u64, body: &SavePageRequest) -> Result<PageSaved, SaveError> {
    send_save(Request::put(&format!("/admin/api/pages/{id}")), body).await
}

/// `POST /admin/api/pages` — create a new page; returns its new id and stored slug.
/// Failures as [`save_page`].
pub async fn create_page(body: &CreatePageRequest) -> Result<PageSaved, SaveError> {
    send_save(Request::post("/admin/api/pages"), body).await
}

/// `GET /admin/api/templates` — the theme's page templates for the editor's Template
/// picker. Any editing role may read them (theme metadata, not content).
pub async fn list_templates() -> Result<Vec<TemplateOption>, ApiError> {
    let resp = Request::get("/admin/api/templates")
        .credentials(RequestCredentials::SameOrigin)
        .send()
        .await
        .map_err(|_| ApiError::Message(NETWORK_ERROR.to_owned()))?;
    if !resp.ok() {
        return Err(classify(resp).await);
    }
    resp.json::<Vec<TemplateOption>>()
        .await
        .map_err(|e| ApiError::Message(e.to_string()))
}

/// `{ id, slug, status, publish_date, timezone }` from a successful page save or
/// create (the rest of the response is ignored). Kept distinct from [`PostCreateResponse`](super::PostCreateResponse) — a
/// page has no `terms`, so widening this shared shape with a defaulted `terms` field
/// would let a page save silently deserialize into a post-shaped path.
#[derive(Deserialize)]
pub struct PageSaved {
    pub id: u64,
    /// The slug the page was saved under (derived from the title when the editor
    /// sends an empty slug).
    #[serde(default)]
    pub slug: String,
    /// The status stored: a publish dated in the future comes back `scheduled`.
    #[serde(default)]
    pub status: String,
    /// The publish date as a wall-clock in the site's time zone
    /// (`YYYY-MM-DDTHH:MM:SS`), or `None` when the entry has none.
    #[serde(default)]
    pub publish_date: Option<String>,
    /// The site time zone `publish_date` is in.
    #[serde(default)]
    pub timezone: String,
    /// The root-relative public path it is (or will be) served at.
    #[serde(default)]
    pub permalink: String,
    /// When the server stored this save (epoch millis): what the editor's
    /// "Saved …" reads. A create answers it as `created_at`.
    #[serde(default, alias = "created_at")]
    pub updated_at: Option<i64>,
}
