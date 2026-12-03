//! Absolute-URL and XML helpers shared by every public document that leaves the page: the
//! syndication feeds ([`crate::feed`]), the sitemap ([`crate::sitemap`]), `robots.txt`
//! ([`crate::robots`]), and the page meta tags (canonical / Open Graph) the chrome composes.
//!
//! ## Which base a URL is built against
//!
//! Two rules, chosen by whether a document can work at all without absolute URLs:
//!
//!   * **Machine-fetched documents** — feeds, the sitemap, `robots.txt` — are useless with
//!     relative URLs (a crawler or feed reader has no base to resolve them against; the sitemap
//!     protocol and the `Sitemap:` robots directive REQUIRE absolute URLs). They use
//!     [`resolve_base`]: the Settings "Site address" (`site.url`) when set, else the request's own
//!     `{scheme}://{host}` so a fresh site works out of the box, else empty (degraded).
//!   * **Page meta tags** (canonical, `og:url`, `og:image`) use [`site_base`]: `site.url` ONLY,
//!     never the request host. A page's meta is an optional enhancement, so it never guesses an
//!     origin from a client-supplied `Host` header. With "Site address" unset the canonical link
//!     is root-relative (valid HTML, resolved against the document URL) and the Open Graph URL
//!     fields — which the protocol requires to be absolute — are omitted.

use ferropress_render_form::SiteSettings;

/// The configured site origin (`site.url`, whitespace and trailing `/` trimmed), or `""` when
/// unset. The base for page meta tags — see the module docs for why it never falls back to the
/// request host.
pub(crate) fn site_base(settings: &SiteSettings) -> &str {
    settings.url.trim().trim_end_matches('/')
}

/// The absolute base origin for a machine-fetched document (feed, sitemap, `robots.txt`).
///
/// `site.url` (trailing `/` trimmed) when set; else the request's `{scheme}://{host}` — a
/// standard CMS fallback so a fresh site's documents are usable before "Site address" is
/// configured; else `""` (a degraded relative-URL document).
pub(crate) fn resolve_base(settings: &SiteSettings, request_origin: Option<&str>) -> String {
    let site = site_base(settings);
    if !site.is_empty() {
        return site.to_owned();
    }
    match request_origin {
        Some(origin) if !origin.trim().is_empty() => origin.trim().trim_end_matches('/').to_owned(),
        _ => String::new(),
    }
}

/// Join an absolute `base` and a root-relative `path` (`"/slug"`). When `base` is empty, returns
/// the path unchanged (degraded relative URL). `base` is already trailing-`/`-trimmed and `path`
/// is leading-`/`-prefixed, so the join introduces exactly one separator.
pub(crate) fn abs_url(base: &str, path: &str) -> String {
    if base.is_empty() {
        path.to_owned()
    } else {
        format!("{base}{path}")
    }
}

/// `abs_url` when `base` is set, else `None` — for the fields (`og:url`, `og:image`) that are
/// only meaningful as absolute URLs and must be omitted rather than emitted relative.
pub(crate) fn abs_url_strict(base: &str, path: &str) -> Option<String> {
    (!base.is_empty()).then(|| format!("{base}{path}"))
}

/// Percent-encode a root-relative URL path for a document that requires RFC 3986 URLs (the
/// sitemap protocol). Every byte outside the unreserved set, `/`, and the sub-delims a path may
/// carry literally is `%XX`-encoded, so a non-ASCII slug (`/café`) becomes `/caf%C3%A9`. An
/// already-encoded `%` is encoded again on purpose: slugs are stored decoded, so a literal `%`
/// in one is data, not an escape.
pub(crate) fn encode_path(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    for b in path.bytes() {
        let keep = b.is_ascii_alphanumeric()
            || matches!(
                b,
                b'-' | b'.'
                    | b'_'
                    | b'~'
                    | b'/'
                    | b'!'
                    | b'$'
                    | b'\''
                    | b'('
                    | b')'
                    | b'*'
                    | b'+'
                    | b','
                    | b';'
                    | b'='
                    | b':'
                    | b'@'
            );
        if keep {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Entity-escape `& < > " '` and DROP XML-1.0-illegal characters, in a SINGLE pass.
///
/// The sole escaper for both text nodes and attribute values — one correctly-ordered pass (each
/// char mapped independently, so no double-escape is possible; sequential `String::replace`
/// would turn `<`→`&lt;`→`&amp;lt;`). It also drops characters outside XML 1.0's `Char`
/// production: C0 controls except tab/LF/CR (`< 0x20`), and the two BMP noncharacters
/// U+FFFE/U+FFFF (valid Rust scalars, outside the C0 range, not among the five entities). One
/// such character makes the ENTIRE document ill-formed — a conformant reader rejects the whole
/// document — so dropping them is a well-formedness guarantee, not cosmetic.
/// (Surrogates cannot occur in a Rust `str`; all `>= 0x10000` scalars are legal `Char`s.)
pub(crate) fn xml_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 16);
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            '\t' | '\n' | '\r' => out.push(c),
            // Other C0 controls + the two illegal BMP noncharacters: XML-illegal, dropped.
            c if (c as u32) < 0x20 => {}
            '\u{FFFE}' | '\u{FFFF}' => {}
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings(url: &str) -> SiteSettings {
        let mut s = SiteSettings::defaults();
        s.url = url.to_owned();
        s
    }

    #[test]
    fn site_base_never_uses_anything_but_site_url() {
        assert_eq!(site_base(&settings(" https://e.com/ ")), "https://e.com");
        assert_eq!(site_base(&settings("")), "");
    }

    #[test]
    fn abs_url_strict_omits_rather_than_degrading() {
        assert_eq!(
            abs_url_strict("https://e.com", "/a").as_deref(),
            Some("https://e.com/a")
        );
        assert_eq!(abs_url_strict("", "/a"), None);
    }

    #[test]
    fn encode_path_escapes_non_ascii_spaces_and_reserved_query_chars() {
        assert_eq!(encode_path("/café/a b"), "/caf%C3%A9/a%20b");
        assert_eq!(encode_path("/a?b#c%d"), "/a%3Fb%23c%25d");
        assert_eq!(encode_path("/plain-slug_1.x~"), "/plain-slug_1.x~");
    }
}
