//! The WordPress-style **draft preview**: render one (possibly unpublished) post
//! through the REAL public theme, in a new browser tab, without publishing or
//! caching it.
//!
//! Unlike the JSON editor API in [`posts`](super::posts), this route returns a full
//! HTML document. It reuses the exact public serve pipeline via
//! [`ferropress_serve::render_preview`] — the one shared block renderer, the media
//! rewrite, and the live site-settings chrome — so what the author previews is
//! byte-for-byte what publishing produces, plus a preview banner and a forced
//! `noindex`. The two differences from the public
//! read path are deliberate and confined to this authenticated route: it skips the
//! publish gate (a draft renders instead of 404ing) and it never touches the
//! prerender cache.
//!
//! Authorization mirrors [`posts::get_one`](super::posts): a valid session is
//! required (the [`AuthedUser`] extractor → 401), and access to the specific post is
//! gated by [`AuthedUser::require_post_access`], which masks a denial as **404** so a
//! lower role cannot use the route as an existence oracle for another author's
//! unpublished drafts. The load, the check and the render are in [`service`], which
//! the MCP preview tools call too; the routes here add only the response headers. It
//! is served under `/admin` so the `Path=/admin` session cookie is sent on the new-tab
//! navigation.

use axum::extract::{Path, State};
use axum::http::{HeaderValue, header};
use axum::response::{Html, IntoResponse, Response};

use super::{AdminError, AuthedUser};
use crate::AppState;

pub mod service;

use service::Kind;

/// `GET /admin/preview/{id}` — render post `id` (any status) through the public theme
/// in preview mode ([`service::render`]). The response carries `Cache-Control: no-store`
/// and `X-Robots-Tag: noindex, nofollow` so this authenticated, unpublished view is
/// never stored by a shared cache nor indexed by a crawler (belt-and-suspenders with
/// the `noindex` meta the preview chrome already emits).
pub async fn preview(
    State(state): State<AppState>,
    who: AuthedUser,
    Path(id): Path<u64>,
) -> Result<Response, AdminError> {
    Ok(respond(
        service::render(&state, &who, Kind::Post, id).await?,
    ))
}

/// `GET /admin/preview/page/{id}` — the page analogue of [`preview`]: same authed +
/// 404-masking + no-store/noindex contract; a page renders with no byline and honors
/// its chosen template.
pub async fn preview_page(
    State(state): State<AppState>,
    who: AuthedUser,
    Path(id): Path<u64>,
) -> Result<Response, AdminError> {
    Ok(respond(
        service::render(&state, &who, Kind::Page, id).await?,
    ))
}

/// The preview document as a response with the `no-store` + `X-Robots-Tag: noindex`
/// headers.
fn respond(html: String) -> Response {
    let mut resp = Html(html).into_response();
    let headers = resp.headers_mut();
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert(
        "X-Robots-Tag",
        HeaderValue::from_static("noindex, nofollow"),
    );
    resp
}
