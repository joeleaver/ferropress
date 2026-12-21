//! The public paths the [`router`](crate::router) answers itself, with an explicit route,
//! before the page fallback ([`serve_page`](crate::serve_page)) — and so before the redirect
//! table, which only the fallback consults.
//!
//! This module is the ONE list of them: the router registers every [`PublicRoute`] from
//! [`PublicRoute::ALL`] (its pattern and its handler both come from here), and mounts the
//! admin and the built bundles at the paths named here, so [`is_routed`] can't drift from what
//! is actually routed. A new public route is a new [`PublicRoute`] variant, never a
//! `.route(…)` written straight into the router.
//!
//! The admin Redirects API refuses a redirect FROM one of these: it could never fire (the
//! route answers first), and an owner who typed it would be told it saved.
//! `tests::redirect_admin::every_claimed_path_is_answered_before_the_redirect_table` proves,
//! for every route in the table, that it really never reaches the redirect table.

use std::borrow::Cow;

use axum::routing::{MethodRouter, get, post};
use ferropress_core::MEDIA_URL_PREFIX;
use ferropress_core::forms::FORM_ENDPOINT_PREFIX;

use crate::AppState;
use crate::error_pages::is_api_path;
use crate::forms::{SENT_SUFFIX, TICKET_SUFFIX};

/// The admin app's one canonical URL (the shell; `/admin/` redirects to it). The whole
/// `/admin` namespace is reserved: the admin API lives under `/admin/api`.
pub(crate) const ADMIN_SHELL: &str = "/admin";
/// The namespace of the built bundles Ferropress serves itself.
pub(crate) const SYSTEM_PREFIX: &str = "/_fp";
/// Where the public-site island bundle is mounted, when one is configured.
pub(crate) const ISLANDS_MOUNT: &str = "/_fp/islands";
/// Where the admin SPA bundle is mounted, when one is configured.
pub(crate) const ADMIN_BUNDLE_MOUNT: &str = "/_fp/admin";
/// Where theme static assets are served (`/_fp/theme/{id}/{version}/{*path}`); always mounted.
/// The same prefix [`ferropress_serve::themes::assets::asset_url`] builds URLs under.
pub(crate) const THEME_ASSETS_MOUNT: &str = "/_fp/theme";
/// The MCP endpoint (Streamable HTTP; see [`crate::mcp`]), mounted with the admin.
pub(crate) const MCP_ENDPOINT: &str = "/mcp";
/// The namespaces reserved for the system whether or not anything is mounted in them yet.
const RESERVED_NAMESPACES: [&str; 3] = [ADMIN_SHELL, SYSTEM_PREFIX, MCP_ENDPOINT];

/// A public route the router registers before the page fallback, on every deployment and
/// without authentication. Registered first, so a post or page slug can never shadow one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PublicRoute {
    /// Liveness probe ([`crate::health`]).
    Healthz,
    /// Readiness probe ([`crate::health`]).
    Readyz,
    /// Island API: semantic search.
    Search,
    /// Island API: live comments (list approved, accept a pending one).
    Comments,
    /// Public media originals (`/media/{token}`), built from the shared URL prefix so it can
    /// never drift from `ferropress_core::media_url`.
    Media,
    /// RSS feed.
    FeedRss,
    /// Atom feed.
    FeedAtom,
    /// `robots.txt`.
    Robots,
    /// The sitemap index.
    Sitemap,
    /// A sitemap part (`/sitemap-{n}.xml`).
    SitemapPart,
    /// The forms enhancer script (`/_fp/forms.js`), which every page with a form loads.
    FormsScript,
    /// Where a form posts (`/_fp/forms/{uuid}`).
    FormSubmit,
    /// The page a browser lands on after a stored post.
    FormSent,
    /// The enhancer's time-to-submit ticket.
    FormTicket,
    /// The enlarge-on-click overlay script (`/_fp/enlarge.js`), which every page showing a
    /// picture that enlarges loads.
    EnlargeScript,
}

impl PublicRoute {
    /// Every public route, in registration order.
    pub(crate) const ALL: [PublicRoute; 15] = [
        PublicRoute::Healthz,
        PublicRoute::Readyz,
        PublicRoute::Search,
        PublicRoute::Comments,
        PublicRoute::Media,
        PublicRoute::FeedRss,
        PublicRoute::FeedAtom,
        PublicRoute::Robots,
        PublicRoute::Sitemap,
        PublicRoute::SitemapPart,
        PublicRoute::FormsScript,
        PublicRoute::FormSubmit,
        PublicRoute::FormSent,
        PublicRoute::FormTicket,
        PublicRoute::EnlargeScript,
    ];

    /// The axum path pattern. A pattern has at most one `{param}`, matching one non-empty
    /// path segment or the rest of one (what [`Self::claims`] relies on).
    pub(crate) fn pattern(self) -> Cow<'static, str> {
        Cow::Borrowed(match self {
            PublicRoute::Healthz => "/healthz",
            PublicRoute::Readyz => "/readyz",
            PublicRoute::Search => "/api/search",
            PublicRoute::Comments => "/api/comments",
            PublicRoute::Media => return Cow::Owned(format!("{MEDIA_URL_PREFIX}{{token}}")),
            PublicRoute::FeedRss => "/feed.xml",
            PublicRoute::FeedAtom => "/feed.atom",
            PublicRoute::Robots => "/robots.txt",
            PublicRoute::Sitemap => "/sitemap.xml",
            PublicRoute::SitemapPart => "/sitemap-{file}",
            PublicRoute::FormsScript => ferropress_core::forms::FORMS_SCRIPT_PATH,
            PublicRoute::FormSubmit => {
                return Cow::Owned(format!("{FORM_ENDPOINT_PREFIX}{{uuid}}"));
            }
            PublicRoute::FormSent => {
                return Cow::Owned(format!("{FORM_ENDPOINT_PREFIX}{{uuid}}{SENT_SUFFIX}"));
            }
            PublicRoute::FormTicket => {
                return Cow::Owned(format!("{FORM_ENDPOINT_PREFIX}{{uuid}}{TICKET_SUFFIX}"));
            }
            PublicRoute::EnlargeScript => ferropress_core::ENLARGE_SCRIPT_PATH,
        })
    }

    /// The handler the router registers at [`Self::pattern`].
    pub(crate) fn handler(self) -> MethodRouter<AppState> {
        match self {
            PublicRoute::Healthz => get(crate::health::healthz),
            PublicRoute::Readyz => get(crate::health::readyz),
            PublicRoute::Search => get(crate::island::search::search),
            PublicRoute::Comments => {
                get(crate::island::comments::list).post(crate::island::comments::create)
            }
            PublicRoute::Media => get(crate::media::serve),
            PublicRoute::FeedRss => get(crate::feed::feed_rss),
            PublicRoute::FeedAtom => get(crate::feed::feed_atom),
            PublicRoute::Robots => get(crate::seo::robots),
            PublicRoute::Sitemap => get(crate::seo::sitemap),
            PublicRoute::SitemapPart => get(crate::seo::sitemap_part),
            PublicRoute::FormsScript => get(crate::core_scripts::forms_script),
            PublicRoute::FormSubmit => post(crate::forms::submit),
            PublicRoute::FormSent => get(crate::forms::sent_page),
            PublicRoute::FormTicket => get(crate::forms::ticket),
            PublicRoute::EnlargeScript => get(crate::core_scripts::enlarge_script),
        }
    }

    /// Whether this route answers `path` (an exact pattern, or a pattern with one non-empty
    /// segment where its `{param}` is).
    fn claims(self, path: &str) -> bool {
        let pattern = self.pattern();
        match pattern.split_once('{') {
            None => path == pattern,
            Some((prefix, rest)) => {
                let suffix = rest.split_once('}').map_or("", |(_, suffix)| suffix);
                path.strip_prefix(prefix)
                    .and_then(|rest| rest.strip_suffix(suffix))
                    .is_some_and(|param| !param.is_empty() && !param.contains('/'))
            }
        }
    }
}

/// Whether the router answers `path` (a canonical redirect source: decoded, one leading `/`,
/// no trailing `/`) with an explicit route or reserves it for the system, so a redirect from
/// it would never be served:
///   * every [`PublicRoute`];
///   * the machine APIs (`/api/…`, `/admin/api…`), whose unknown paths answer a JSON 404;
///   * the whole [`ADMIN_SHELL`], [`SYSTEM_PREFIX`] and [`MCP_ENDPOINT`] namespaces — the
///     admin app, the built bundles and MCP, some mounted only when configured, all
///     reserved.
pub(crate) fn is_routed(path: &str) -> bool {
    PublicRoute::ALL.iter().any(|route| route.claims(path))
        || is_api_path(path)
        || RESERVED_NAMESPACES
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
            "/readyz",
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
            "/_fp/forms.js",
            "/_fp/enlarge.js",
            "/mcp",
            "/mcp/x",
        ] {
            assert!(is_routed(path), "{path}");
        }
    }

    #[test]
    fn every_mount_is_inside_a_reserved_namespace() {
        for mount in [
            ADMIN_SHELL,
            ISLANDS_MOUNT,
            ADMIN_BUNDLE_MOUNT,
            THEME_ASSETS_MOUNT,
            MCP_ENDPOINT,
        ] {
            assert!(is_routed(mount), "{mount}");
            assert!(is_routed(&format!("{mount}/x.js")), "{mount}");
        }
    }

    /// The mount the router serves theme assets at is the prefix the serve layer builds their
    /// URLs under.
    #[test]
    fn theme_asset_urls_live_under_the_theme_assets_mount() {
        assert_eq!(
            ferropress_serve::themes::assets::THEME_ASSET_URL_PREFIX,
            format!("{THEME_ASSETS_MOUNT}/")
        );
    }

    #[test]
    fn a_param_pattern_claims_one_non_empty_segment() {
        assert!(PublicRoute::SitemapPart.claims("/sitemap-1.xml"));
        assert!(!PublicRoute::SitemapPart.claims("/sitemap-"));
        assert!(!PublicRoute::SitemapPart.claims("/sitemap-1/x"));
        assert!(PublicRoute::Media.claims("/media/abc"));
        assert!(!PublicRoute::Media.claims("/media/"));
        assert!(PublicRoute::FormSubmit.claims("/_fp/forms/x"));
        assert!(!PublicRoute::FormSubmit.claims("/_fp/forms/x/sent"));
        assert!(PublicRoute::FormSent.claims("/_fp/forms/x/sent"));
        assert!(!PublicRoute::FormSent.claims("/_fp/forms//sent"));
        assert!(!PublicRoute::FormSent.claims("/_fp/forms/x/ticket"));
        assert!(PublicRoute::Healthz.claims("/healthz"));
        assert!(!PublicRoute::Healthz.claims("/healthz/x"));
        assert!(PublicRoute::Readyz.claims("/readyz"));
        assert!(!PublicRoute::Readyz.claims("/readyz/x"));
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
            "/mcpx",
        ] {
            assert!(!is_routed(path), "{path}");
        }
    }
}
