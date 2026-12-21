//! The read path's author-archive pieces that sit around [`ferropress_serve`]'s own: an
//! author's feed, the `/page/1` normalization of an author archive, and the 301 from an
//! imported WordPress author's old address (`docs/import.md`, *Old URLs*).
//!
//! All three rank as the archive itself does, below the redirect table and content
//! (`ferropress_serve`'s author archives, "Precedence").

use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};

use ferropress_serve::{ImportedTarget, author_archive_url};

use crate::{AppState, public_doc};

/// Answer `path` when it is the feed of a live author archive (`/author/{slug}/feed`,
/// `/author/{slug}/feed/atom`). `None` for any other path, and for a feed whose archive
/// content shadows, which then resolves like any other path.
pub(crate) async fn serve_feed(
    state: &AppState,
    headers: &HeaderMap,
    path: &str,
) -> Option<Response> {
    let settings = state.settings.current();
    let authors = state.authors.current();
    let index = state.content_index.current();
    let route = ferropress_serve::author_feed_route(&settings, &authors, &index, path)?;
    let origin = public_doc::request_origin(headers);
    let render = state.cache.begin_render();
    let built = ferropress_serve::serve_author_feed(
        &state.store,
        &render,
        state.custom.as_ref(),
        &settings,
        &authors,
        &index,
        &route,
        origin.as_deref(),
    )
    .await;
    match built {
        Ok(Some(xml)) => Some(public_doc::respond(
            headers,
            route.format().content_type(),
            xml,
        )),
        Ok(None) => None,
        Err(e) => {
            tracing::error!(%path, error = %e, "author feed render failed");
            Some(crate::error_pages::page_server_error(state))
        }
    }
}

/// Whether the trimmed key `base` is a live author archive's page-1 path (see
/// [`ferropress_serve::is_author_archive`]). A store fault answers no: the `/page/1` request
/// then falls through to the ordinary resolution instead of failing.
pub(crate) async fn archive_owns(state: &AppState, base: &str) -> bool {
    let index = state.content_index.current();
    let authors = state.authors.current();
    let settings = state.settings.current();
    match ferropress_serve::is_author_archive(&state.store, &index, &authors, &settings, base).await
    {
        Ok(owned) => owned,
        Err(e) => {
            tracing::warn!(%base, error = %e, "checking for an author archive failed");
            false
        }
    }
}

/// The 301 from an imported author's WordPress address (`/author/<nicename>`, with any
/// `/page/{n}`, `/feed` or `/feed/atom` after it) to the same place in that author's archive
/// here, for a path nothing else answered. The nicename is the default WordPress makes from
/// the login ([`ferropress_serve::ImportedLinks::author_by_nicename`]). A name that is a
/// live author's slug is that author's own address and is never sent elsewhere; an author
/// without an archive (archives off, no published posts) gets no 301, so the path stays a
/// 404.
pub(crate) fn old_address(state: &AppState, path: &str, query: Option<&str>) -> Option<Response> {
    if state.imported_links.is_empty() {
        return None;
    }
    let key = ferropress_serve::slug_from_path(path);
    let rest = key.strip_prefix("author/")?;
    let (nicename, suffix) = match rest.split_once('/') {
        Some((nicename, tail)) => (nicename, suffix_of(tail)?),
        None => (rest, String::new()),
    };
    let authors = state.authors.current();
    if nicename.is_empty() || authors.by_slug(nicename).is_some() {
        return None;
    }
    let settings = state.settings.current();
    let index = state.content_index.current();
    let url = state
        .imported_links
        .author_by_nicename(nicename, &settings.url)
        .into_iter()
        .find_map(|target| match target {
            ImportedTarget::User(user) => author_archive_url(&settings, &authors, &index, user),
            _ => None,
        })?;
    let mut location = format!("{url}{suffix}");
    if let Some(query) = query.filter(|q| !q.is_empty()) {
        location = format!("{location}?{query}");
    }
    Some(
        (
            StatusCode::MOVED_PERMANENTLY,
            [(header::LOCATION, location)],
        )
            .into_response(),
    )
}

/// The part of an old author address after the nicename, kept on the way to the new one:
/// `page/{n}` (n above 1, as an archive's pages are numbered), `feed` or `feed/atom`.
fn suffix_of(tail: &str) -> Option<String> {
    match tail {
        "feed" | "feed/atom" => Some(format!("/{tail}")),
        _ => match ferropress_serve::strip_page_suffix(tail)? {
            ("", n) => Some(format!("/page/{n}")),
            _ => None,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::suffix_of;

    #[test]
    fn only_an_archives_own_suffixes_are_kept() {
        assert_eq!(suffix_of("feed").as_deref(), Some("/feed"));
        assert_eq!(suffix_of("feed/atom").as_deref(), Some("/feed/atom"));
        assert_eq!(suffix_of("page/2").as_deref(), Some("/page/2"));
        for tail in [
            "page/1", "page/0", "page/02", "page/x", "feed/rss", "other", "",
        ] {
            assert_eq!(suffix_of(tail), None, "{tail}");
        }
    }
}
