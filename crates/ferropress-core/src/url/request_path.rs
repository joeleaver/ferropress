//! The one form a site path takes on each side of the wire.
//!
//! ## Stored and compared: decoded
//!
//! A post's `slug`, a page's materialized `path` and a term's `slug` are stored as the text
//! they are (`café-ünïcödé`, `日本語`), never percent-encoded. Every internal comparison of
//! paths (content and archive resolution, the prerender cache keys, the front-page check)
//! is between paths in this **decoded** form.
//!
//! ## Received: decoded exactly once, by [`decode_request_path`]
//!
//! A browser sends a request path percent-encoded (`/caf%C3%A9-%C3%BCn...`); a client may
//! also send raw UTF-8. [`decode_request_path`] turns either into the decoded form by
//! decoding each `%XX` escape exactly once, upper- or lower-case hex alike. A double-encoded
//! `%25C3%25A9` therefore decodes to the literal text `%C3%A9`, which no slug written as
//! `é` equals: it is a different path, as RFC 3986 says.
//!
//! A path is refused (`None`, answered as not found) when no stored path could equal it:
//!
//! * its escapes don't decode to UTF-8 (`/a%FF`);
//! * it holds an encoded `/` (`%2F`, `%2f`): RFC 3986 makes `%2F` data inside a segment,
//!   not a separator, and a slug can't hold a `/`. Decoding it would serve `/about/team`
//!   again at `/about%2Fteam` as well (Apache refuses these the same way by default);
//! * it holds a control character, escaped or raw (`%00`), or a `.` or `..` segment
//!   (`/a/%2E%2E/b`): no slug, redirect source or media alias can be either.
//!
//! The redirect table and the media-alias table key a request with this same function
//! ([`crate::redirects::lookup_key`]), so every table agrees on what path a request is for.
//!
//! ## Sent: encoded exactly once, by [`crate::encode_path`]
//!
//! Every root-relative link the site generates from a stored path (permalinks, archive and
//! feed links, the canonical URL, pagers, `Location` headers, the sitemap) is the decoded
//! path percent-encoded once with [`crate::encode_path`]: `/café` is sent as `/caf%C3%A9`,
//! and a literal `?`, `#` or `%` in a slug as `%3F`, `%23`, `%25`. That is exactly what
//! [`decode_request_path`] reads back, so a generated link always reaches the page it was
//! generated from.

use percent_encoding::percent_decode_str;

/// A request path (as the request line carries it: percent-encoded, or raw UTF-8) in the
/// decoded form paths are stored and compared in. See the [module docs](self) for the
/// rules; `None` when no stored path could equal it.
///
/// `/caf%C3%A9`, `/caf%c3%a9` and `/café` are all `/café`; `/a%2541` is `/a%41`; `/a%2Fb`,
/// `/a%FF`, `/a%00` and `/a/%2E%2E/b` are `None`.
pub fn decode_request_path(raw: &str) -> Option<String> {
    if has_encoded_slash(raw) {
        return None;
    }
    let decoded = percent_decode_str(raw).decode_utf8().ok()?;
    if decoded.chars().any(char::is_control) {
        return None;
    }
    if decoded
        .split('/')
        .any(|segment| segment == "." || segment == "..")
    {
        return None;
    }
    Some(decoded.into_owned())
}

/// Whether `raw` holds the escape `%2F` (either case): an encoded `/`. A double-encoded
/// `%252F` is not one (it decodes to the literal text `%2F`).
pub(crate) fn has_encoded_slash(raw: &str) -> bool {
    raw.as_bytes()
        .windows(3)
        .any(|w| w[0] == b'%' && w[1] == b'2' && w[2].eq_ignore_ascii_case(&b'f'))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::encode_path;

    #[test]
    fn a_browser_encoded_path_decodes_to_the_stored_text() {
        assert_eq!(
            decode_request_path("/caf%C3%A9-%C3%BCn%C3%AFc%C3%B6d%C3%A9").as_deref(),
            Some("/café-ünïcödé")
        );
        assert_eq!(
            decode_request_path("/%E6%97%A5%E6%9C%AC%E8%AA%9E").as_deref(),
            Some("/日本語")
        );
    }

    #[test]
    fn hex_digits_may_be_either_case() {
        assert_eq!(decode_request_path("/caf%c3%a9").as_deref(), Some("/café"));
        assert_eq!(decode_request_path("/caf%C3%a9").as_deref(), Some("/café"));
    }

    #[test]
    fn raw_utf8_is_already_decoded() {
        assert_eq!(decode_request_path("/café").as_deref(), Some("/café"));
        assert_eq!(decode_request_path("/日本語/").as_deref(), Some("/日本語/"));
    }

    #[test]
    fn escapes_are_decoded_exactly_once() {
        // Double-encoded: the literal text `%C3%A9`, never `é`.
        assert_eq!(
            decode_request_path("/caf%25C3%25A9").as_deref(),
            Some("/caf%C3%A9")
        );
        assert_eq!(decode_request_path("/a%2541").as_deref(), Some("/a%41"));
    }

    #[test]
    fn an_encoded_slash_is_refused_in_either_case() {
        assert_eq!(decode_request_path("/about%2Fteam"), None);
        assert_eq!(decode_request_path("/about%2fteam"), None);
        // A double-encoded slash is the literal text `%2F`, not a slash.
        assert_eq!(decode_request_path("/a%252Fb").as_deref(), Some("/a%2Fb"));
    }

    #[test]
    fn invalid_utf8_is_refused() {
        assert_eq!(decode_request_path("/a%FF"), None);
        assert_eq!(decode_request_path("/caf%C3"), None);
    }

    #[test]
    fn control_characters_and_dot_segments_are_refused() {
        assert_eq!(decode_request_path("/a%00b"), None);
        assert_eq!(decode_request_path("/a%0Ab"), None);
        assert_eq!(decode_request_path("/a/%2E%2E/b"), None);
        assert_eq!(decode_request_path("/a/../b"), None);
        assert_eq!(decode_request_path("/a/%2e/b"), None);
        // Dots inside a segment are ordinary text.
        assert_eq!(decode_request_path("/a..b/.x").as_deref(), Some("/a..b/.x"));
    }

    #[test]
    fn a_stray_percent_is_kept_as_text() {
        assert_eq!(decode_request_path("/100%").as_deref(), Some("/100%"));
        assert_eq!(decode_request_path("/a%zz").as_deref(), Some("/a%zz"));
    }

    /// What the site sends is what it reads back: encoding a stored path and decoding the
    /// request for it round-trips, whatever the slug holds.
    #[test]
    fn an_encoded_link_decodes_back_to_its_path() {
        for path in [
            "/café-ünïcödé",
            "/日本語",
            "/about/チーム",
            "/what?",
            "/c#",
            "/100%",
            "/a%41",
            "/plain",
            "/",
        ] {
            assert_eq!(
                decode_request_path(&encode_path(path)).as_deref(),
                Some(path),
                "{path}"
            );
        }
    }
}
