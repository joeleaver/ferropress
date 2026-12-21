//! Public syndication feeds — `GET /feed.xml` (RSS 2.0) and `GET /feed.atom` (Atom 1.0), and
//! the feeds the page fallback claims: the comments feed, a term archive's, and each post's
//! and page's own comments feed ([`entry_feed`], [`moved_entry_feed`]).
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
use axum::response::{IntoResponse, Response};

use ferropress_core::error::Result;
use ferropress_core::value::Object;
use ferropress_serve::{FeedFormat, FeedRoute};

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
        &state.content_index.current(),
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

/// Serve a feed the page fallback claimed ([`ferropress_serve::feed_route`]): the comments feed
/// or a term archive's feed. Same ETag / conditional-GET handling as the site feeds.
pub(crate) async fn serve_route(
    state: &AppState,
    headers: &HeaderMap,
    route: FeedRoute,
) -> Response {
    let origin = public_doc::request_origin(headers);
    let render = state.cache.begin_render();
    let settings = state.settings.current();
    let authors = state.authors.current();
    let (format, built) = match route {
        FeedRoute::Comments(format) => (
            format,
            ferropress_serve::serve_comments_feed(
                &state.store,
                &render,
                &state.content_index.current(),
                &settings,
                &authors,
                format,
                origin.as_deref(),
            )
            .await,
        ),
        FeedRoute::Term {
            term_id,
            term_path,
            format,
        } => (
            format,
            ferropress_serve::serve_term_feed(
                &state.store,
                &render,
                state.custom.as_ref(),
                &settings,
                &authors,
                &state.content_index.current(),
                &state.taxonomies.current(),
                term_id,
                &term_path,
                format,
                origin.as_deref(),
            )
            .await,
        ),
    };
    match built {
        Ok(xml) => public_doc::respond(headers, format.content_type(), xml),
        Err(e) => {
            tracing::error!(error = %e, "feed render failed");
            crate::error_pages::page_server_error(state)
        }
    }
}

/// The post or page whose own comments feed the decoded `path` is (`<permalink>/feed` for RSS,
/// `<permalink>/feed/atom`), with the feed's format. `None` when the path names no published
/// post or page, when the entry is the posts page (a listing, never shown as a single), and
/// when a published page sits at the path itself (a child page slugged `feed` keeps its
/// address).
pub(crate) async fn entry_with_feed_at(
    state: &AppState,
    path: &str,
) -> Result<Option<(&'static str, Object, FeedFormat)>> {
    let Some((base, format)) = ferropress_serve::entry_feed_path(path) else {
        return Ok(None);
    };
    if state.chrome().chrome().posts_page_at(base).is_some() {
        return Ok(None);
    }
    let Some((entry_type, entry)) =
        ferropress_serve::resolve_published_entity(&state.store, base).await?
    else {
        return Ok(None);
    };
    let at_path = ferropress_serve::slug_from_path(path);
    let taken = ferropress_serve::resolve_published_entity(&state.store, at_path).await?;
    Ok(taken.is_none().then_some((entry_type, entry, format)))
}

/// A published post's or page's own comments feed
/// ([`ferropress_serve::serve_entry_comments_feed`]), when `path` is one
/// ([`entry_with_feed_at`]); `None` sends the request on down the fallback.
/// Asked right after the archive feeds, so a stale redirect recorded at a live entry's feed
/// never hides it.
pub(crate) async fn entry_feed(
    state: &AppState,
    headers: &HeaderMap,
    path: &str,
) -> Option<Response> {
    let (entry_type, entry, format) = match entry_with_feed_at(state, path).await {
        Ok(found) => found?,
        Err(e) => {
            tracing::error!(%path, error = %e, "comments feed lookup failed");
            return Some(crate::error_pages::page_server_error(state));
        }
    };
    let origin = public_doc::request_origin(headers);
    // Taken before the live settings below are read (see `serve_page`).
    let render = state.cache.begin_render();
    let built = ferropress_serve::serve_entry_comments_feed(
        &state.store,
        &render,
        &state.settings.current(),
        &state.authors.current(),
        entry_type,
        &entry,
        format,
        origin.as_deref(),
    )
    .await;
    Some(match built {
        Ok(xml) => public_doc::respond(headers, format.content_type(), xml),
        Err(e) => {
            tracing::error!(%path, error = %e, "comments feed render failed");
            crate::error_pages::page_server_error(state)
        }
    })
}

/// The comments feed of a post or page that moved: `{old path}/feed` 301s to
/// `{new path}/feed` when the redirect table sends `{old path}` to a published post or page
/// ([`ferropress_serve::RedirectMap::lookup_moved_feed`]). `raw` is the request path as sent.
pub(crate) async fn moved_entry_feed(state: &AppState, raw: &str) -> Option<Response> {
    let (entry_path, target) = state.redirects.lookup_moved_feed(raw)?;
    let key = ferropress_serve::slug_from_path(&entry_path);
    if state.chrome().chrome().posts_page_at(key).is_some() {
        return None;
    }
    match ferropress_serve::resolve_published_entity(&state.store, key).await {
        Ok(Some(_)) => {
            let status = axum::http::StatusCode::from_u16(target.status)
                .unwrap_or(axum::http::StatusCode::MOVED_PERMANENTLY);
            Some((status, [(axum::http::header::LOCATION, target.to)]).into_response())
        }
        Ok(None) => None,
        Err(e) => {
            tracing::error!(path = %raw, error = %e, "moved comments feed lookup failed");
            Some(crate::error_pages::page_server_error(state))
        }
    }
}
