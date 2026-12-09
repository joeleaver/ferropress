//! Feed XML helpers: absolutizing a body's root-relative URLs and the RFC date formats.

use time::format_description::well_known::{Rfc2822, Rfc3339};

use crate::datefmt;

/// Absolutize root-relative `src`/`href` attribute values in a rendered HTML body against
/// `base`, at COMPOSE time (never baked — keeps the cached body base-independent).
///
/// A feed is fetched off-origin, so a reader has no base URI to resolve `src="/media/{uuid}"` or
/// `href="/slug"` against → images and internal links break. This prefixes `base` onto any
/// `src`/`href` value that begins with a single `/`. Left untouched: protocol-relative `//host`,
/// fragments `#`, `mailto:`/`https:`/other schemes, and already-absolute URLs (none start with a
/// lone `/`). A no-op when `base` is empty (degraded relative feed).
///
/// **Only rewrites inside a start tag** (`<…>`). The rewrite is done per-tag, never over the
/// text between tags: the renderer escapes literal angle brackets in TEXT and CODE to
/// `&lt;`/`&gt;` (`html_escape::encode_text`), so a `src="/…"` a reader typed as prose or pasted
/// into a code sample is never inside a real tag and is correctly skipped — only genuine element
/// attributes absolutize. (Within a tag, attribute VALUES have their `"` escaped to `&quot;`, so
/// a literal `src="/` there can't occur either; the only matches are real attributes.)
///
/// Runs BEFORE [`xml_escape`] (an HTML-level rewrite on the raw body, then the whole string is
/// text-escaped into the content element).
pub(super) fn absolutize_root_relative(html: &str, base: &str) -> String {
    if base.is_empty() {
        return html.to_owned();
    }
    let mut out = String::with_capacity(html.len() + 64);
    let mut rest = html;
    while let Some(lt) = rest.find('<') {
        // Text before the tag (prose / escaped code) is NEVER rewritten.
        out.push_str(&rest[..lt]);
        let from_lt = &rest[lt..];
        match from_lt.find('>') {
            Some(gt) => {
                // Rewrite `src`/`href` only within this `<…>` start tag.
                let tag = &from_lt[..=gt];
                let step = prefix_root_relative(tag, "src", base);
                out.push_str(&prefix_root_relative(&step, "href", base));
                rest = &from_lt[gt + 1..];
            }
            // Unterminated `<` (not expected from the renderer): emit the remainder verbatim.
            None => {
                out.push_str(from_lt);
                return out;
            }
        }
    }
    out.push_str(rest);
    out
}

/// Prefix `base` onto every `{attr}="/..."` value that is root-relative (a single leading `/`,
/// not protocol-relative `//`). One pass; leaves all other values untouched. Helper for
/// [`absolutize_root_relative`].
pub(super) fn prefix_root_relative(html: &str, attr: &str, base: &str) -> String {
    let head = format!("{attr}=\"");
    let needle = format!("{head}/"); // e.g. `src="/`
    if !html.contains(&needle) {
        return html.to_owned();
    }
    let mut out = String::with_capacity(html.len() + base.len());
    let mut rest = html;
    while let Some(pos) = rest.find(&needle) {
        let after = pos + needle.len(); // index just past the leading '/'
        if rest[after..].starts_with('/') {
            // Protocol-relative `//host` — leave untouched; copy through the needle and advance.
            out.push_str(&rest[..after]);
            rest = &rest[after..];
            continue;
        }
        // Rewrite `{attr}="/...` -> `{attr}="{base}/...`.
        out.push_str(&rest[..pos]);
        out.push_str(&head);
        out.push_str(base);
        out.push('/');
        rest = &rest[after..];
    }
    out.push_str(rest);
    out
}

/// Format epoch millis as an RFC-2822 date (RSS `<pubDate>` / `<lastBuildDate>`), or `None` if
/// the instant is out of the formatter's range (clamp-to-epoch already applied). A `None` lets
/// the caller OMIT the optional date element rather than crash — no stored date can 500 the feed.
pub(super) fn rfc2822(millis: i64) -> Option<String> {
    datefmt::millis_to_utc(millis).format(&Rfc2822).ok()
}

/// Format epoch millis as an RFC-3339 date (Atom `<published>` / `<updated>`), or `None` on a
/// range error. See [`rfc2822`].
pub(super) fn rfc3339(millis: i64) -> Option<String> {
    datefmt::millis_to_utc(millis).format(&Rfc3339).ok()
}
