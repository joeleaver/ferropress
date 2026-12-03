//! Which public paths the [`router`](crate::router) answers itself, with an explicit route,
//! before the page fallback ([`serve_page`](crate::serve_page)) — and so before the redirect
//! table, which only the fallback consults.
//!
//! The admin Redirects API refuses a redirect FROM one of these: it could never fire (the
//! route answers first), and an owner who typed it would be told it saved. Kept beside the
//! router's own list in spirit: a new explicit route adds its path here, and
//! `tests::redirect_admin::every_claimed_path_is_answered_before_the_redirect_table` proves
//! each explicit route really never reaches the table.

use ferropress_core::MEDIA_URL_PREFIX;

use crate::error_pages::is_api_path;

/// Exact paths with their own route.
const EXACT: &[&str] = &[
    "/healthz",
    "/feed.xml",
    "/feed.atom",
    "/robots.txt",
    "/sitemap.xml",
];

/// Whether the router answers `path` (a canonical redirect source: decoded, one leading `/`,
/// no trailing `/`) with an explicit route or reserves it for the system, so a redirect from
/// it would never be served:
///   * the exact routes in [`EXACT`];
///   * a `/sitemap-{part}` document and a `/media/{token}` original (one segment each);
///   * the machine APIs (`/api/…`, `/admin/api…`);
///   * the whole `/admin` and `/_fp` namespaces — the admin app and the built bundles, some
///     mounted only when configured, all reserved.
pub(crate) fn is_routed(path: &str) -> bool {
    if EXACT.contains(&path) || is_api_path(path) {
        return true;
    }
    if path
        .strip_prefix("/sitemap-")
        .is_some_and(|rest| !rest.contains('/'))
    {
        return true;
    }
    if path
        .strip_prefix(MEDIA_URL_PREFIX)
        .is_some_and(|token| !token.is_empty() && !token.contains('/'))
    {
        return true;
    }
    ["/admin", "/_fp"]
        .iter()
        .any(|ns| path == *ns || path.starts_with(&format!("{ns}/")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn routes_and_system_namespaces_are_claimed() {
        for path in [
            "/healthz",
            "/feed.xml",
            "/feed.atom",
            "/robots.txt",
            "/sitemap.xml",
            "/sitemap-1.xml",
            "/sitemap-anything",
            "/media/abc",
            "/api/search",
            "/api/x",
            "/admin",
            "/admin/api",
            "/admin/api/posts",
            "/admin/preview/1",
            "/admin/anything",
            "/_fp",
            "/_fp/admin/ferropress_admin.js",
        ] {
            assert!(is_routed(path), "{path}");
        }
    }

    #[test]
    fn ordinary_paths_reach_the_fallback() {
        for path in [
            "/feed",
            "/api",
            "/media",
            "/media/a/b",
            "/sitemap",
            "/administrator",
            "/wp/sms-opt-in",
            "/wp-admin",
            "/old-page",
        ] {
            assert!(!is_routed(path), "{path}");
        }
    }
}
