//! Public search-engine documents — `GET /robots.txt`, `GET /sitemap.xml`, and the
//! `GET /sitemap-{n}.xml` parts of an indexed sitemap.
//!
//! Like the feeds, these are explicit routes registered BEFORE the page fallback (so no
//! post/page slug can shadow them — the top-level slugs are also reserved at save), are
//! un-authenticated, and are mounted on every deployment. The documents themselves are built in
//! `ferropress_serve` ([`ferropress_serve::serve_sitemap`] is cache-first like the feed;
//! [`ferropress_serve::compose_robots`] is a pure function of the live settings); these handlers
//! resolve the request origin (the absolute-base fallback when "Site address" is unset), map a
//! non-existent document to the site's 404 page, and answer with conditional-GET headers.

use axum::extract::{Path, Request, State};
use axum::http::HeaderMap;
use axum::response::Response;

use ferropress_serve::{ROBOTS_CONTENT_TYPE, SITEMAP_CONTENT_TYPE, SitemapDoc};

use crate::{AppState, public_doc};

/// `GET /robots.txt`.
pub async fn robots(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let origin = public_doc::request_origin(&headers);
    let body = ferropress_serve::compose_robots(&state.settings.current(), origin.as_deref());
    public_doc::respond(&headers, ROBOTS_CONTENT_TYPE, body)
}

/// `GET /sitemap.xml` — the urlset, or the sitemap index once the site outgrows one file.
pub async fn sitemap(State(state): State<AppState>, headers: HeaderMap) -> Response {
    render(state, &headers, SitemapDoc::Root, "/sitemap.xml").await
}

/// `GET /sitemap-{n}.xml` — one part of an indexed sitemap; an out-of-range part number (or any
/// part while the sitemap fits in one file) is the site's 404.
///
/// The route captures every top-level path starting `sitemap-`, but only the exact
/// `sitemap-{n}.xml` shape is a sitemap part: anything else (`/sitemap-tips`, a post) is handed
/// to the ordinary page handler, so the route never shadows content. Only the part shape itself
/// is reserved from slugs ([`is_sitemap_part`]).
pub async fn sitemap_part(
    State(state): State<AppState>,
    Path(file): Path<String>,
    req: Request,
) -> Response {
    let Some(n) = parse_part(&file) else {
        return crate::serve_page(State(state), req).await;
    };
    // The route is GET-only: any other method never reaches here — the router's
    // method-not-allowed fallback answers it with the site's HTML 405 page.
    let path = format!("/sitemap-{file}");
    render(state, req.headers(), SitemapDoc::Part(n), &path).await
}

/// Whether a top-level path segment is a sitemap part's (`sitemap-{n}.xml`) — reserved from
/// content slugs, since that route answers it.
pub(crate) fn is_sitemap_part(segment: &str) -> bool {
    segment
        .strip_prefix("sitemap-")
        .and_then(parse_part)
        .is_some()
}

/// The part number in a `sitemap-{n}.xml` route capture (`"{n}.xml"`): the canonical decimal
/// spelling of `n >= 1` only, so each part has exactly one URL.
fn parse_part(file: &str) -> Option<usize> {
    let digits = file.strip_suffix(".xml")?;
    let n: usize = digits.parse().ok()?;
    (n >= 1 && digits == n.to_string()).then_some(n)
}

async fn render(state: AppState, headers: &HeaderMap, doc: SitemapDoc, path: &str) -> Response {
    let origin = public_doc::request_origin(headers);
    // Taken before the live snapshots below are read (see `serve_page`).
    let ticket = state.cache.begin_render();
    match ferropress_serve::serve_sitemap(
        &state.store,
        &ticket,
        &state.settings.current(),
        &state.taxonomies.current(),
        doc,
        origin.as_deref(),
    )
    .await
    {
        Ok(Some(xml)) => public_doc::respond(headers, SITEMAP_CONTENT_TYPE, xml),
        Ok(None) => crate::error_pages::page_not_found(&state, path).await,
        Err(e) => {
            tracing::error!(error = %e, "sitemap render failed");
            crate::error_pages::page_server_error(&state)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{is_sitemap_part, parse_part};

    #[test]
    fn part_numbers_have_one_canonical_spelling() {
        assert_eq!(parse_part("1.xml"), Some(1));
        assert_eq!(parse_part("12.xml"), Some(12));
        for bad in ["0.xml", "01.xml", "+1.xml", "1", "1.XML", "x.xml", ".xml"] {
            assert_eq!(parse_part(bad), None, "{bad}");
        }
        assert!(is_sitemap_part("sitemap-3.xml"));
        assert!(!is_sitemap_part("sitemap-tips"));
        assert!(!is_sitemap_part("sitemap"));
    }
}
