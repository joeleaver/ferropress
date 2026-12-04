//! The admin **Redirects** API — WordPress's Redirection plugin, built in.
//! Administrator-only ([`Capability::ManageRedirects`]):
//!
//! * `GET /admin/api/redirects` — every redirect, by `from_path`: the ones a site owner
//!   added AND the ones recorded automatically when a page or post moved, each with its
//!   `origin` (`"manual"` or `"auto"`).
//! * `POST /admin/api/redirects` — add one (201); it is `"manual"`.
//! * `PUT /admin/api/redirects/{id}` — change one (all three fields); it is `"manual"` from
//!   then on, an automatic one included.
//! * `DELETE /admin/api/redirects/{id}` — remove one (204), automatic ones included.
//!
//! A body is `{ "from_path": "/old", "to_path": "/new" | "https://…", "status_code": 301 }`
//! (`status_code` optional, default 301). Paths are read as typed (`%`-escapes decoded once)
//! and answered in the escaped form ([`ferropress_core::redirects`]), which reads back as
//! itself: a row's paths sent back as listed are unchanged. A rejected value is a 400 — or a 409 for a clash
//! with something that already exists — naming the field, in the admin's usual error shape.
//!
//! A manual redirect's source can't be taken by a post or page: creating or moving one
//! onto it is refused until an administrator deletes the redirect. An automatic one is
//! retired by content that takes its path. See [`service`].
//!
//! The handlers only parse the request and shape the response; the work, every rule and the
//! capability check live in [`service`], the layer any other admin surface (MCP) calls too.
//!
//! ## On the public site at once
//!
//! The public read path answers redirects from a live in-memory table, before the prerender
//! cache, which the regen loop reloads off the change feed whenever a `Redirect` row is
//! written (`ferropress_serve::redirects`). So a write here takes effect as soon as the loop
//! sees it — on every instance — with no page to regenerate and no cached page to evict.

pub mod service;
#[cfg(test)]
mod tests;

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};

use ferropress_core::redirects::RedirectOrigin;

use super::{AdminError, AdminJson, AuthedUser};
use crate::AppState;

pub use service::{RedirectInput, RedirectPatch};

/// One redirect as the API shows it.
#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct RedirectRow {
    pub id: u64,
    /// The path visitors arrive at, in the escaped form (`/café`, `/my%20old%20page`; no
    /// trailing `/`). Sent back unchanged, it is the same path.
    pub from_path: String,
    /// Where they are sent: a local path in the escaped form (with any `?query`/`#fragment`)
    /// or an `http(s)` URL.
    pub to_path: String,
    /// 301, 302, 307 or 308.
    pub status_code: u32,
    /// `"manual"` (an administrator's: content can't take its path) or `"auto"` (recorded
    /// when content moved: content that takes its path retires it).
    pub origin: RedirectOrigin,
}

/// `GET /admin/api/redirects` body.
#[derive(Serialize)]
pub struct RedirectList {
    pub redirects: Vec<RedirectRow>,
}

/// `POST`/`PUT` response body: the redirect as stored.
#[derive(Serialize)]
pub struct RedirectResponse {
    pub redirect: RedirectRow,
}

/// `POST`/`PUT` request body.
#[derive(Deserialize)]
pub struct RedirectBody {
    pub from_path: String,
    pub to_path: String,
    /// Omitted: 301.
    #[serde(default)]
    pub status_code: Option<u32>,
}

impl From<RedirectBody> for RedirectInput {
    fn from(body: RedirectBody) -> Self {
        RedirectInput {
            from_path: body.from_path,
            to_path: body.to_path,
            status_code: body.status_code,
        }
    }
}

/// `GET /admin/api/redirects`.
pub async fn list(
    State(state): State<AppState>,
    who: AuthedUser,
) -> Result<Json<RedirectList>, AdminError> {
    let redirects = service::list(&state, &who).await?;
    Ok(Json(RedirectList { redirects }))
}

/// `POST /admin/api/redirects` — 201 with the stored row.
pub async fn create(
    State(state): State<AppState>,
    who: AuthedUser,
    AdminJson(body): AdminJson<RedirectBody>,
) -> Result<(StatusCode, Json<RedirectResponse>), AdminError> {
    let redirect = service::create(&state, &who, body.into()).await?;
    Ok((StatusCode::CREATED, Json(RedirectResponse { redirect })))
}

/// `PUT /admin/api/redirects/{id}`.
pub async fn update(
    State(state): State<AppState>,
    who: AuthedUser,
    Path(id): Path<u64>,
    AdminJson(body): AdminJson<RedirectBody>,
) -> Result<Json<RedirectResponse>, AdminError> {
    let redirect = service::update(&state, &who, id, body.into()).await?;
    Ok(Json(RedirectResponse { redirect }))
}

/// `DELETE /admin/api/redirects/{id}` — 204.
pub async fn delete(
    State(state): State<AppState>,
    who: AuthedUser,
    Path(id): Path<u64>,
) -> Result<StatusCode, AdminError> {
    service::delete(&state, &who, id).await?;
    Ok(StatusCode::NO_CONTENT)
}
