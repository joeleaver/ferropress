//! Links to the static front page's own address, written by hand in content.
//!
//! The static front page answers at `/`, and its own address (`/welcome`) redirects there. A
//! link the site builds asks [`ContentIndex::canonical_href`] and gets `/`. A link an author
//! typed into a post's text is stored as typed, so it is changed as the page is composed:
//! the stored content and the cached body keep the page's own address, and picking another
//! front page changes every such link on the next request, with no page rebuilt.

use std::borrow::Cow;

use ferropress_core::decode_request_path;
use ferropress_render_form::SiteSettings;

use crate::content::slug_from_path;
use crate::content_index::ContentIndex;
use crate::site_url::site_base;

const HREF: &str = " href=\"";

/// The front page's own address, to look for in rendered HTML.
pub(crate) struct FrontLinks<'a> {
    /// Its path without the leading slash, decoded.
    own: &'a str,
    /// The site's address, which an absolute link to the page starts with; `""` when unset.
    base: &'a str,
}

impl<'a> FrontLinks<'a> {
    /// `None` when the front page is the list of posts, or a page that is not published.
    pub(crate) fn of(index: &'a ContentIndex, settings: &'a SiteSettings) -> Option<Self> {
        let own = index.front_page_href(settings.front_page_id)?;
        Some(Self {
            own: slug_from_path(own),
            base: site_base(settings),
        })
    }

    /// `html` with every link to the page's own address (site-relative, or absolute on the
    /// site's own address) going to `/`, its query and fragment kept.
    ///
    /// Only the `href` of an `<a …>` tag is looked at, in the double quotes the renderer
    /// writes: it escapes `<` in text and code, so an address shown as text is left alone.
    /// A link this misses (in single quotes in a Custom HTML block, say) still arrives, by
    /// the redirect.
    pub(crate) fn rewrite<'h>(&self, html: &'h str) -> Cow<'h, str> {
        let mut out = String::new();
        let mut copied = 0;
        let mut at = 0;
        while let Some(open) = html[at..].find("<a ").map(|i| at + i) {
            let Some(end) = html[open..].find('>').map(|i| open + i) else {
                break;
            };
            at = end;
            let tag = &html[open..end];
            let Some(start) = tag.find(HREF).map(|i| open + i + HREF.len()) else {
                continue;
            };
            let Some(len) = html[start..end].find('"') else {
                continue;
            };
            if let Some(to) = self.at_root(&html[start..start + len]) {
                out.push_str(&html[copied..start]);
                out.push_str(&to);
                copied = start + len;
            }
        }
        if copied == 0 {
            return Cow::Borrowed(html);
        }
        out.push_str(&html[copied..]);
        Cow::Owned(out)
    }

    /// The address at the root for `href`, if it is the page's own.
    fn at_root(&self, href: &str) -> Option<String> {
        let (base, local) = match href.strip_prefix(self.base) {
            Some(rest) if !self.base.is_empty() => (self.base, rest),
            _ => ("", href),
        };
        // `//host/…` is another site's.
        if !local.starts_with('/') || local.starts_with("//") {
            return None;
        }
        let (path, suffix) = local.split_at(local.find(['?', '#']).unwrap_or(local.len()));
        let decoded = decode_request_path(path)?;
        (slug_from_path(&decoded) == self.own).then(|| format!("{base}/{suffix}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rewritten(own: &str, base: &str, html: &str) -> String {
        FrontLinks { own, base }.rewrite(html).into_owned()
    }

    #[test]
    fn links_to_the_front_pages_own_address_go_to_the_root() {
        for (href, to) in [
            ("/welcome", "/"),
            ("/welcome/", "/"),
            ("/welcome#team", "/#team"),
            ("/welcome/?a=1&amp;b=2#x", "/?a=1&amp;b=2#x"),
            ("https://press.example/welcome", "https://press.example/"),
        ] {
            assert_eq!(
                rewritten(
                    "welcome",
                    "https://press.example",
                    &format!(r#"<p>Go <a class="b" href="{href}" rel="x">home</a>.</p>"#)
                ),
                format!(r#"<p>Go <a class="b" href="{to}" rel="x">home</a>.</p>"#),
            );
        }
        assert_eq!(
            rewritten(
                "café",
                "",
                r#"<a href="/caf%C3%A9">1</a><a href="/café">2</a>"#
            ),
            r#"<a href="/">1</a><a href="/">2</a>"#,
        );
    }

    #[test]
    fn every_other_address_is_left_as_it_is() {
        for html in [
            r#"<a href="/welcome/team">child</a>"#,
            r#"<a href="/welcome/feed">feed</a>"#,
            r#"<a href="/welcome-back">other</a>"#,
            r#"<a href="//welcome">another host</a>"#,
            r#"<a href="https://other.example/welcome">another site</a>"#,
            r#"<a href="https://press.example.org/welcome">another site</a>"#,
            r##"<a href="#welcome">fragment</a>"##,
            r#"<a href="">empty</a>"#,
            r#"<a data-href="/welcome">not a link</a>"#,
            r#"<img src="/welcome">"#,
            "<code>&lt;a href=\"/welcome\"&gt;</code>",
            r#"<a href="/welcome"#,
            "",
        ] {
            assert_eq!(rewritten("welcome", "https://press.example", html), html);
        }
        // With no site address set, an absolute link names some other site.
        let absolute = r#"<a href="https://press.example/welcome">x</a>"#;
        assert_eq!(rewritten("welcome", "", absolute), absolute);
    }
}
