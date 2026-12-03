//! `robots.txt`, composed live from the current settings on every request — a pure function of
//! "Search engine visibility" and the site base, so it is current the moment either changes and
//! needs no cache or regeneration.
//!
//! * Visible: every crawler may fetch the site except the machine API (`/api/`) and the admin
//!   (`/admin` exactly — `$` anchors it so a post slugged `admin-tips` stays crawlable — and the
//!   admin bundle under `/_fp/admin/`), and the file points at the sitemap.
//! * Not visible: `Disallow: /` for everyone and no `Sitemap:` line (the sitemap then 404s) —
//!   the file-level twin of the `noindex` robots meta every page carries in that state.
//!
//! The `Sitemap:` directive requires an absolute URL, so it uses the machine-document base
//! ([`resolve_base`]): "Site address", else the request origin. With neither, the line is
//! omitted rather than written relative.

use ferropress_render_form::SiteSettings;

use crate::site_url::resolve_base;

/// The `Content-Type` the HTTP handler sets on `robots.txt`.
pub const ROBOTS_CONTENT_TYPE: &str = "text/plain; charset=utf-8";

/// Compose `robots.txt` for the current settings.
pub fn compose_robots(settings: &SiteSettings, request_origin: Option<&str>) -> String {
    if !settings.search_engine_visible {
        return "User-agent: *\nDisallow: /\n".to_owned();
    }
    let mut s =
        String::from("User-agent: *\nDisallow: /api/\nDisallow: /admin$\nDisallow: /_fp/admin/\n");
    let base = resolve_base(settings, request_origin);
    if !base.is_empty() {
        s.push_str(&format!("\nSitemap: {base}/sitemap.xml\n"));
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings(url: &str, visible: bool) -> SiteSettings {
        let mut s = SiteSettings::defaults();
        s.url = url.to_owned();
        s.search_engine_visible = visible;
        s
    }

    #[test]
    fn visible_site_allows_content_and_points_at_the_sitemap() {
        let txt = compose_robots(&settings("https://e.com/", true), Some("http://other"));
        assert_eq!(
            txt,
            "User-agent: *\nDisallow: /api/\nDisallow: /admin$\nDisallow: /_fp/admin/\n\nSitemap: https://e.com/sitemap.xml\n"
        );
    }

    #[test]
    fn unset_site_address_falls_back_to_the_request_origin_then_omits() {
        let s = settings("", true);
        assert!(
            compose_robots(&s, Some("http://req.host"))
                .ends_with("Sitemap: http://req.host/sitemap.xml\n")
        );
        assert!(!compose_robots(&s, None).contains("Sitemap:"));
    }

    #[test]
    fn hidden_site_disallows_everything_and_lists_no_sitemap() {
        assert_eq!(
            compose_robots(&settings("https://e.com", false), None),
            "User-agent: *\nDisallow: /\n"
        );
    }
}
