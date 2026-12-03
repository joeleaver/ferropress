//! Public syndication feeds — `GET /feed.xml` (RSS 2.0) and `GET /feed.atom` (Atom 1.0).
//!
//! Both are explicit routes registered BEFORE the page fallback (see [`crate::router`]), so they
//! are never subject to the permalink resolver and can't be shadowed by a post/page slug. Like
//! [`crate::media`], they are **un-authenticated** and mounted on every deployment (not gated on
//! `AppState.admin`) — feeds are public.
//!
//! The heavy lifting (cache-first envelope + live compose) lives in
//! [`ferropress_serve::serve_feed`]; these handlers only (1) resolve the request's origin (the
//! absolute-base fallback used when `site.url` is unset), (2) set the correct XML `Content-Type`,
//! and (3) implement conditional GET (`ETag` + `304 Not Modified`) so aggregators that poll
//! frequently can revalidate cheaply — (1) and (3) via [`crate::public_doc`], shared with the
//! sitemap and `robots.txt`.

use axum::extract::State;
use axum::http::HeaderMap;
use axum::response::Response;

use ferropress_serve::FeedFormat;

use crate::{AppState, public_doc};

/// `GET /feed.xml` — the RSS 2.0 feed.
pub async fn feed_rss(State(state): State<AppState>, headers: HeaderMap) -> Response {
    render(state, &headers, FeedFormat::Rss).await
}

/// `GET /feed.atom` — the Atom 1.0 feed.
pub async fn feed_atom(State(state): State<AppState>, headers: HeaderMap) -> Response {
    render(state, &headers, FeedFormat::Atom).await
}

/// Compose the requested feed and return it with the right content type + conditional-GET
/// headers. A backend/render fault is logged and returned as a generic 500 (never leaked).
async fn render(state: AppState, headers: &HeaderMap, format: FeedFormat) -> Response {
    let origin = public_doc::request_origin(headers);
    // Taken before the live snapshots below are read (see `serve_page`).
    let render = state.cache.begin_render();
    let xml = match ferropress_serve::serve_feed(
        &state.store,
        &render,
        state.custom.as_ref(),
        &state.settings.current(),
        &state.authors.current(),
        format,
        origin.as_deref(),
    )
    .await
    {
        Ok(xml) => xml,
        Err(e) => {
            tracing::error!(feed = format.path(), error = %e, "feed render failed");
            return crate::error_pages::page_server_error(&state);
        }
    };

    // Aggregators poll often: answer with a strong ETag and a bodyless 304 on a match.
    public_doc::respond(headers, format.content_type(), xml)
}
