//! The site's analytics snippet, added by core to the head of every public page.
//!
//! The snippet comes from the `analytics.*` site setting
//! ([`Analytics`](ferropress_render_form::Analytics)): a provider core knows and an id that
//! passed the provider's format check. Nothing a person types becomes markup: the snippet is
//! fixed per provider, and the id (letters, digits and `-` by then) is escaped wherever it
//! appears, and only ever in attribute values, never inside the script.
//!
//! **Where it goes.** Core puts it in the page the theme rendered, just before the head
//! closes ([`insert_in_head`]), so it works with every theme and a theme has nothing to add.
//! A theme's own head scripts come before it, which is where a consent default (Google's
//! consent mode) has to be. Only the public page paths add it: the themed pages, the
//! not-found page and a form's result page ([`Serving`](crate::themes::live::Serving)). The admin, its post preview
//! and the theme preview never do.
//!
//! **Live, like the rest of the chrome.** A cached envelope holds only a page's body, and
//! the head is composed from the live settings at every request, so a change to the setting
//! shows on every page already cached, at the next request, with nothing evicted.
//!
//! **CSP.** Public pages carry no `Content-Security-Policy` of core's (the islands' loader is
//! an inline script too). The inline part of the snippet is the same bytes for every site
//! and id, so a site that adds a CSP at its proxy can allow it by hash:
//! [`GA4_INLINE_SHA256`], plus `https://www.googletagmanager.com` for the loader and Google's
//! collection hosts for `connect-src`.

use ferropress_render_form::{Analytics, AnalyticsProvider};

use crate::content::escape_html;

/// The inline script of the GA4 snippet. It reads the measurement id from its own
/// `data-measurement-id` attribute, so these bytes never change with the site.
pub const GA4_INLINE_SCRIPT: &str = "window.dataLayer=window.dataLayer||[];\
function gtag(){dataLayer.push(arguments);}\
gtag('js',new Date());\
gtag('config',document.currentScript.dataset.measurementId);";

/// The CSP source for [`GA4_INLINE_SCRIPT`]: `'sha256-…'` over its bytes. `docs/analytics.md`
/// quotes it; a test keeps the two equal.
pub const GA4_INLINE_SHA256: &str = "'sha256-HaBLg6w08INoJNxUO/YIItOb7kmDl/Wjch8AdQGSuyE='";

/// The head markup for `analytics`: the provider's loader and its configuration.
pub fn head_snippet(analytics: &Analytics) -> String {
    let id = escape_html(analytics.id.as_str());
    match analytics.provider {
        AnalyticsProvider::Ga4 => format!(
            "<script async src=\"https://www.googletagmanager.com/gtag/js?id={id}\"></script>\n\
             <script data-fp-analytics=\"ga4\" data-measurement-id=\"{id}\">{GA4_INLINE_SCRIPT}</script>\n"
        ),
    }
}

/// `html` with `analytics`' snippet added in its head; `html` as it was when the site has no
/// analytics.
pub fn with_analytics(html: String, analytics: Option<&Analytics>) -> String {
    match analytics {
        Some(analytics) => insert_in_head(html, &head_snippet(analytics)),
        None => html,
    }
}

/// `html` with `snippet` inserted just before the head closes: before the first `</head>`
/// tag, or, in a document that leaves it out (HTML allows that), before `<body>`. Comments
/// and the text of `script`, `style`, `title`, `textarea` and `noscript` are skipped, so a
/// `</head>` written inside one is not taken for the tag. A document with neither tag is
/// returned unchanged: there is no head to put the snippet in.
pub fn insert_in_head(mut html: String, snippet: &str) -> String {
    match head_insertion_point(&html) {
        Some(at) => {
            html.insert_str(at, snippet);
            html
        }
        None => {
            tracing::debug!(
                "the rendered page has no </head> or <body>; nothing added to its head"
            );
            html
        }
    }
}

/// Elements whose content is text up to their own end tag, so no tag inside counts.
const TEXT_ELEMENTS: &[&str] = &["script", "style", "title", "textarea", "noscript"];

/// The byte offset of the first `</head>` (or, failing that, `<body>`) tag in `html`, outside
/// comments and [`TEXT_ELEMENTS`].
fn head_insertion_point(html: &str) -> Option<usize> {
    let mut i = 0;
    while let Some(off) = html[i..].find('<') {
        let at = i + off;
        let rest = &html[at..];
        if let Some(comment) = rest.strip_prefix("<!--") {
            i = at + 4 + comment.find("-->")? + 3;
            continue;
        }
        if tag_is(rest, "</head") || tag_is(rest, "<body") {
            return Some(at);
        }
        if let Some(name) = TEXT_ELEMENTS.iter().find(|n| tag_is(&rest[1..], n)) {
            // Skip to the element's end tag; an element left open runs to the end.
            let close = format!("</{name}");
            let body_start = at + 1 + name.len();
            i = find_tag_ci(html, body_start, &close)? + close.len();
            continue;
        }
        i = at + 1;
    }
    None
}

/// Whether `s` starts with the tag opener `open` (ASCII case-insensitive), ended by `>`,
/// `/` or whitespace, so `<body` is not `<bodyguard` and `<head` is not `<header`.
fn tag_is(s: &str, open: &str) -> bool {
    let n = open.len();
    s.len() > n
        && s.as_bytes()[..n].eq_ignore_ascii_case(open.as_bytes())
        && matches!(
            s.as_bytes()[n],
            b'>' | b'/' | b' ' | b'\t' | b'\n' | b'\r' | b'\x0c'
        )
}

/// The offset of the first `close` tag opener in `html` at or after `from`, ASCII
/// case-insensitive and ended as [`tag_is`] requires.
fn find_tag_ci(html: &str, from: usize, close: &str) -> Option<usize> {
    let mut i = from;
    while let Some(off) = html[i..].find("</") {
        let at = i + off;
        if tag_is(&html[at..], close) {
            return Some(at);
        }
        i = at + 2;
    }
    None
}

#[cfg(test)]
#[path = "analytics_tests.rs"]
mod tests;
