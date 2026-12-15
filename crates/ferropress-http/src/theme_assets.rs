//! Theme static assets — `GET /_fp/theme/{id}/{version}/{*path}`.
//!
//! Serves a file a theme ships under its `assets/` folder (see
//! [`ferropress_serve::themes::assets`]). The bytes come from the in-memory theme registry,
//! never the filesystem, so `path` can only ever name a file the theme loader admitted: a
//! `..`, a hidden file or an escaping symlink has no entry to find, and answers 404.
//!
//! `version` is the theme's asset version, a hash over all its assets. A request for the
//! CURRENT version is immutable and cached for a year. For a theme served from a stored live
//! revision, the bytes are that revision's (loaded from the blob store), and while it holds a
//! fallback revision, the fallback's version is current too: a page the fallback rendered
//! links its own assets (theme-editing design, section 4.4). A request for any other version (a page
//! a browser cached before the theme changed) still gets the current file rather than a broken
//! page, but with `no-cache`, so the stale URL is never cached as if it were that version.
//! Every response carries a strong `ETag`, and `If-None-Match` answers 304.

use axum::body::Body;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};

use crate::AppState;

/// The `Cache-Control` of a current-version asset: its URL changes whenever its bytes do.
const IMMUTABLE: &str = "public, max-age=31536000, immutable";
/// The `Cache-Control` of an asset requested under a stale version.
const REVALIDATE: &str = "no-cache";

/// `GET /_fp/theme/{id}/{version}/{*path}` — one theme asset, or the site's not-found page.
pub(crate) async fn serve(
    State(state): State<AppState>,
    Path((id, version, path)): Path<(String, String, String)>,
    headers: HeaderMap,
) -> Response {
    let Some(served) = state.theme.asset_for(&id, &version, &path) else {
        let url = ferropress_serve::themes::assets::asset_url(&id, &version, &path);
        return crate::error_pages::page_not_found(&state, &url).await;
    };
    let asset = served.asset;
    let cache_control = if served.current {
        IMMUTABLE
    } else {
        REVALIDATE
    };
    let etag = HeaderValue::from_str(&asset.etag).expect("an ETag is quoted hex");
    let mut response = if if_none_match(&headers, &asset.etag) {
        StatusCode::NOT_MODIFIED.into_response()
    } else {
        let mut response = Response::new(Body::from(asset.bytes));
        response.headers_mut().insert(
            header::CONTENT_TYPE,
            HeaderValue::from_str(&asset.content_type).expect("a guessed MIME type is ASCII"),
        );
        response
    };
    let out = response.headers_mut();
    out.insert(header::ETAG, etag);
    out.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static(cache_control),
    );
    out.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    response
}

/// Whether the request's `If-None-Match` lists `etag` (or is `*`). Weak validators match too,
/// as RFC 9110 prescribes for `If-None-Match`.
pub(crate) fn if_none_match(headers: &HeaderMap, etag: &str) -> bool {
    headers
        .get_all(header::IF_NONE_MATCH)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(','))
        .map(str::trim)
        .any(|tag| tag == "*" || tag.trim_start_matches("W/") == etag)
}
