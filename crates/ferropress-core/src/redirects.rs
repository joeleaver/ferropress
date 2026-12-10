//! The rules of a [`Redirect`](crate::entity::redirect::Redirect) row: what a
//! `from_path`, a `to_path` and a `status_code` may be, the one canonical form
//! each is stored in, and how a request path is matched against them.
//!
//! Three callers share this module, so none can disagree with another:
//!   * the admin Redirects API (`ferropress-http`), which validates what a site
//!     owner types before writing a row;
//!   * the live redirect table (`ferropress-serve::redirects`), which reads stored rows
//!     with [`StoredPaths::of_row`] and request paths with [`lookup_key`], and builds each
//!     `Location` header with [`Destination::location`];
//!   * the wasm admin SPA, which runs the same validators for inline errors before
//!     a save is sent.
//!
//! ## The one form a path is written in
//!
//! A redirect's source path, and the path of a local destination, are always written in
//! ONE text form: the escaped form ([`path_from_decoded`]). It is what is stored
//! (`from_path`, `to_path`), what the admin API, MCP and the SPA show, what their forms send
//! back, and what the duplicate, loop and repoint checks compare. It is the decoded path
//! (`/café`, as slugs are stored), with one leading `/` and no trailing `/`
//! ([`normalize_path`]), in which every character the field rules would refuse or read
//! differently is written as its `%` escape: each `%` (the literal path `/a%41` is
//! `/a%2541`), each whitespace or control character (`/my%20old%20page`), and `?` and `#`
//! (`/x%3Fy`, so a path is never mistaken for a path plus a query). Everything else,
//! non-ASCII included, is written as itself.
//!
//! The form is a fixed point of the field rules: [`validate_source`] and
//! [`parse_destination`] read text as a person types it (escapes decoded once) and return
//! this form, and given this form they return it unchanged. So any client may send back
//! what it was shown, and two paths are the same exactly when their escaped forms are equal.
//!
//! A browser sends a request path percent-encoded, so [`lookup_key`] decodes it once (with
//! [`crate::decode_request_path`], as the page fallback does for content) and writes it in
//! the escaped form before matching. An encoded `/` (`%2F`) is never read as a `/`, so a
//! path typed with one is refused. A local `Location` is the decoded path
//! re-encoded with [`crate::encode_path`]. A local destination's `?query#fragment` is kept
//! as typed (non-ASCII bytes percent-encoded in the `Location`); an off-site destination is
//! stored as the `url` crate serializes it (already encoded, ASCII host).
//!
//! A source is matched on its path only: it carries no query or fragment.
//!
//! Rows written before this form stored the decoded path itself, which is ambiguous (a
//! decoded `?` in a destination's path reads as the start of a query, and a literal `%`
//! can't be told from an escape). Such a row has no [`ESCAPED_PATHS_FIELD`]: it is read as
//! the decoded form it is ([`StoredPaths::of_row`]), and rewritten in the escaped form at
//! start-up ([`backfill_escaped_paths`]) or whenever it is next written.
//!
//! ## Origin
//!
//! A row is automatic (recorded when content moved) or manual (an administrator's);
//! content writes may retire only the first. See [`RedirectOrigin`].

use std::collections::{HashMap, HashSet};

use ammonia::Url;
use percent_encoding::percent_decode_str;

use crate::input::InvalidInput;

mod origin;
mod stored;
pub use origin::{MANUAL_FIELD, RedirectOrigin};
pub use stored::{
    ESCAPED_PATHS_FIELD, PathBackfill, StoredPaths, backfill_escaped_paths, is_escaped,
};

/// The redirect statuses a row may carry: 301 (moved permanently), 302 (found),
/// 307 (temporary, method kept) and 308 (permanent, method kept).
pub const REDIRECT_STATUSES: [u32; 4] = [301, 302, 307, 308];

/// The status a redirect gets when none is chosen: a permanent move, as a moved
/// page records and as WordPress's Redirection plugin defaults to.
pub const DEFAULT_REDIRECT_STATUS: u32 = 301;

/// The longest `from_path` or `to_path` accepted, in characters. Browsers and
/// servers commonly cap a URL near 2 000 characters.
pub const MAX_REDIRECT_CHARS: usize = 2000;

/// The field keys the validators name in an [`InvalidInput`].
pub const FROM_FIELD: &str = "from_path";
/// See [`FROM_FIELD`].
pub const TO_FIELD: &str = "to_path";
/// See [`FROM_FIELD`].
pub const STATUS_FIELD: &str = "status_code";

/// The refusal for a `from_path` another redirect already starts from (the API's
/// 409, and the SPA's check against the list it shows).
pub const SOURCE_TAKEN: &str = "a redirect from this path already exists; edit that one instead";

/// A status's reason phrase, for a picker or a list (`None` for a status a
/// redirect can't have).
pub fn status_label(code: u32) -> Option<&'static str> {
    match code {
        301 => Some("Moved Permanently"),
        302 => Some("Found"),
        307 => Some("Temporary Redirect"),
        308 => Some("Permanent Redirect"),
        _ => None,
    }
}

/// Normalize a site path for redirect keying: one leading `/`, no trailing `/` (the
/// root stays `"/"`). `"/about/team/"`, `"about/team"` and `"/about/team"` all become
/// `"/about/team"`. Neither decodes nor escapes, so a path keeps whichever form it was given
/// in (the escaped form never escapes a `/`); a request path is keyed with [`lookup_key`].
pub fn normalize_path(path: &str) -> String {
    let trimmed = path.trim_matches('/');
    if trimmed.is_empty() {
        "/".to_owned()
    } else {
        format!("/{trimmed}")
    }
}

/// The key a REQUEST path is looked up under: decoded once by
/// [`crate::decode_request_path`] (the same function the page fallback reads content paths
/// with, so the tables and content always agree on what path a request is for), then
/// written in the escaped form ([`path_from_decoded`]). So `/caf%C3%A9/` and `/caf%c3%a9`
/// find the row stored as `/café`, and `/my%20old%20page` the one stored as
/// `/my%20old%20page`. `None` for a path that function refuses: escapes that don't decode
/// to UTF-8, an encoded `/` (`%2F`), a control character or a `.`/`..` segment. No stored
/// path can be any of those (the field rules refuse them), and keying such a path as sent
/// would let the bytes `/a%FF` match the literal path `/a%25FF`.
pub fn lookup_key(request_path: &str) -> Option<String> {
    crate::decode_request_path(request_path).map(|decoded| path_from_decoded(&decoded))
}

/// A decoded path (a request's, or a post's or page's `/slug`) in the escaped form every
/// redirect path is written in (see the module docs): [`normalize_path`]ed, with each `%`,
/// whitespace or control character, `?` and `#` written as its `%XX` escape (one per UTF-8
/// byte). `/my old page/` is `/my%20old%20page`, `/a%41` is `/a%2541`, `/café` is `/café`.
pub fn path_from_decoded(decoded: &str) -> String {
    let normalized = normalize_path(decoded);
    let mut escaped = String::with_capacity(normalized.len());
    for c in normalized.chars() {
        if c == '%' || c == '?' || c == '#' || c.is_whitespace() || c.is_control() {
            let mut utf8 = [0; 4];
            for b in c.encode_utf8(&mut utf8).bytes() {
                escaped.push_str(&format!("%{b:02X}"));
            }
        } else {
            escaped.push(c);
        }
    }
    escaped
}

/// The decoded path an escaped one stands for: the inverse of [`path_from_decoded`].
fn decoded_path(escaped: &str) -> String {
    percent_decode_str(escaped).decode_utf8_lossy().into_owned()
}

/// Check the path a redirect is FROM and return it in the escaped form it is stored in. It
/// must be a local absolute path (`/old-page`), not the site root, with no query, fragment,
/// whitespace, empty segment or `.`/`..` segment. Percent-escapes are decoded once and a
/// trailing `/` dropped, then the path is written in the escaped form: `/wp/sms-opt-in/` is
/// `/wp/sms-opt-in`, `/caf%C3%A9` is `/café`, and `/a%2541` stays `/a%2541`.
pub fn validate_source(raw: &str) -> Result<String, InvalidInput> {
    let err = |m: &str| InvalidInput::new(FROM_FIELD, m);
    let s = raw.trim();
    if s.is_empty() {
        return Err(err("enter the path to redirect from, like /old-page"));
    }
    check_length(FROM_FIELD, s)?;
    if has_web_scheme(s) {
        return Err(err(
            "enter only the path, starting with / (this site's own address is implied)",
        ));
    }
    if s.contains(['?', '#']) {
        return Err(err(
            "a redirect matches the path only: remove the ?query or #fragment",
        ));
    }
    let path = local_path(FROM_FIELD, s)?;
    if path == "/" {
        return Err(err("the home page can't be redirected"));
    }
    Ok(path)
}

/// Where a redirect sends the visitor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Destination {
    /// A path on this site. `path` is in the escaped form (see the module docs), so it
    /// holds no literal `?` or `#`; `suffix` is the `?query` and/or `#fragment` typed
    /// after it (empty when none).
    Local { path: String, suffix: String },
    /// An absolute `http(s)` URL on another site, as the `url` crate serializes it.
    External(String),
}

impl Destination {
    /// The stored `to_path` value, which is also how it is shown and sent back: the
    /// escaped path then the suffix, or the off-site URL. [`Destination::from_stored`] and
    /// [`parse_destination`] both read it back as exactly this destination.
    pub fn stored(&self) -> String {
        match self {
            Destination::Local { path, suffix } => format!("{path}{suffix}"),
            Destination::External(url) => url.clone(),
        }
    }

    /// The local path (escaped form), when the destination is on this site.
    pub fn local_path(&self) -> Option<&str> {
        match self {
            Destination::Local { path, .. } => Some(path),
            Destination::External(_) => None,
        }
    }

    /// The `Location` header value: a local path percent-encoded (the decoded path through
    /// [`crate::encode_path`], so `/x%3Fy` stays `/x%3Fy` and `/café` is `/caf%C3%A9`; its
    /// suffix with any non-ASCII byte encoded), an external URL as stored.
    pub fn location(&self) -> String {
        match self {
            Destination::Local { path, suffix } => {
                format!(
                    "{}{}",
                    crate::encode_path(&decoded_path(path)),
                    encode_non_ascii(suffix)
                )
            }
            Destination::External(url) => url.clone(),
        }
    }

    /// Read a `to_path` stored in the escaped form (for serving, and for the loop and
    /// repoint checks; which form a row is in is [`StoredPaths::of_row`]'s to tell). It is
    /// split at its first `?` or `#` (the escaped path holds neither) and normalized, never
    /// decoded: `/a%2541` stays `/a%2541`, and `/x%3Fy` is the path `/x%3Fy` with no query.
    /// A value that is neither a local path nor an `http(s)` URL with a host (only ever
    /// written by hand) is served as the local path it normalizes to, which can never leave
    /// the site.
    pub fn from_stored(stored: &str) -> Destination {
        Self::read_stored(stored, normalize_path)
    }

    /// Read a `to_path` a row without [`ESCAPED_PATHS_FIELD`] stored, from before the
    /// escaped form: its path is the decoded path itself. It is split where it always was
    /// when served (at the first `?` or `#`), and its path written in the escaped form.
    pub(crate) fn from_decoded_stored(stored: &str) -> Destination {
        Self::read_stored(stored, path_from_decoded)
    }

    /// [`from_stored`](Self::from_stored), with `path_form` writing a stored local path in
    /// the escaped form.
    fn read_stored(stored: &str, path_form: fn(&str) -> String) -> Destination {
        let s = stored.trim();
        if has_web_scheme(s) {
            if let Ok(url) = Url::parse(s)
                && matches!(url.scheme(), "http" | "https")
                && url.host_str().is_some_and(|h| !h.is_empty())
            {
                return Destination::External(url.to_string());
            }
        } else if s.starts_with('/') && !s.starts_with("//") {
            let (path, suffix) = split_suffix(s);
            return Destination::Local {
                path: path_form(path),
                suffix: suffix.to_owned(),
            };
        }
        Destination::Local {
            path: path_form(s),
            suffix: String::new(),
        }
    }

    /// This destination with its local path moved from `old` to `new` (both escaped form),
    /// keeping any `?query`/`#fragment`; `None` when it doesn't point at `old`. Used when a
    /// page or post moves, so a redirect to `/old?x=1` follows it to `/new?x=1`.
    pub fn repointed(&self, old: &str, new: &str) -> Option<Destination> {
        match self {
            Destination::Local { path, suffix } if path == old => Some(Destination::Local {
                path: new.to_owned(),
                suffix: suffix.clone(),
            }),
            _ => None,
        }
    }
}

/// Check where a redirect points and return it parsed: a local path (`/new-page`,
/// optionally with `?query`/`#fragment`; the root `/` is allowed) or an absolute
/// `http://`/`https://` URL with a host. Anything else, including a
/// protocol-relative `//host/…` and every other scheme, is refused.
pub fn parse_destination(raw: &str) -> Result<Destination, InvalidInput> {
    let err = |m: &str| InvalidInput::new(TO_FIELD, m);
    let s = raw.trim();
    if s.is_empty() {
        return Err(err(
            "enter where to send visitors: a path like /new-page or a full https:// address",
        ));
    }
    check_length(TO_FIELD, s)?;
    if s.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(err("an address can't contain spaces (write %20)"));
    }
    if s.starts_with('/') && !s.starts_with("//") {
        let (path, suffix) = split_suffix(s);
        return Ok(Destination::Local {
            path: local_path(TO_FIELD, path)?,
            suffix: suffix.to_owned(),
        });
    }
    if has_web_scheme(s) {
        let url = Url::parse(s).map_err(|e| InvalidInput::new(TO_FIELD, format!("{e}")))?;
        if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none_or(str::is_empty) {
            return Err(err("a full address needs http:// or https:// and a host"));
        }
        return Ok(Destination::External(url.to_string()));
    }
    Err(err(
        "start with / for a page on this site, or http:// or https:// for another site",
    ))
}

/// Check a chosen status, defaulting to [`DEFAULT_REDIRECT_STATUS`] when none is
/// given.
pub fn validate_status(code: Option<u32>) -> Result<u32, InvalidInput> {
    let code = code.unwrap_or(DEFAULT_REDIRECT_STATUS);
    if REDIRECT_STATUSES.contains(&code) {
        Ok(code)
    } else {
        Err(InvalidInput::new(
            STATUS_FIELD,
            "the status must be 301, 302, 307 or 308",
        ))
    }
}

/// Refuse a redirect `from → to` that would send a visitor in a circle: straight
/// back to itself, or round a chain of other redirects in `table` (every OTHER row,
/// keyed by its `from_path` in the escaped form) back to `from`. The error names the circle.
pub fn check_no_loop(
    from: &str,
    to: &Destination,
    table: &HashMap<String, Destination>,
) -> Result<(), InvalidInput> {
    let Some(first) = to.local_path() else {
        return Ok(());
    };
    if first == from {
        return Err(InvalidInput::new(
            TO_FIELD,
            "a redirect can't point to its own path",
        ));
    }
    let mut chain = vec![from.to_owned(), first.to_owned()];
    let mut seen: HashSet<&str> = HashSet::from([from, first]);
    let mut at = first;
    while let Some(next) = table.get(at).and_then(Destination::local_path) {
        chain.push(next.to_owned());
        if next == from {
            return Err(InvalidInput::new(
                TO_FIELD,
                format!("this would make a redirect loop: {}", chain.join(" → ")),
            ));
        }
        if !seen.insert(next) {
            // A circle among the other rows that doesn't pass through `from`: not
            // one this redirect makes, and serving already stops on it.
            break;
        }
        at = next;
    }
    Ok(())
}

/// Validate a typed local path (`raw` starts with one `/`, has no query or fragment): no
/// whitespace or control character, escapes that decode to UTF-8, no empty or `.`/`..`
/// segment. Returns it decoded once and written in the escaped form ([`path_from_decoded`]).
pub(crate) fn local_path(field: &'static str, raw: &str) -> Result<String, InvalidInput> {
    let err = |m: &str| InvalidInput::new(field, m);
    if !raw.starts_with('/') || raw.starts_with("//") {
        return Err(err("a path starts with a single /"));
    }
    if raw.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(err("a path can't contain spaces (write %20)"));
    }
    // A request's `%2F` is never read as a `/` (`crate::url::request_path`), so a path typed
    // with one could never be matched: refuse it rather than store `/a/b` for `/a%2Fb`.
    if crate::url::has_encoded_slash(raw) {
        return Err(err(
            "a path can't contain an encoded / (%2F): write the / itself",
        ));
    }
    let decoded = percent_decode_str(raw)
        .decode_utf8()
        .map_err(|_| err("the path's %-escapes aren't valid UTF-8"))?;
    if decoded.chars().any(char::is_control) {
        return Err(err("the path can't contain control characters"));
    }
    let trimmed = decoded.trim_start_matches('/');
    let trimmed = trimmed.strip_suffix('/').unwrap_or(trimmed);
    if !trimmed.is_empty() {
        for segment in trimmed.split('/') {
            if segment.is_empty() {
                return Err(err("the path has an empty segment (//)"));
            }
            if segment == "." || segment == ".." {
                return Err(err("the path can't contain . or .. segments"));
            }
        }
    }
    Ok(path_from_decoded(&decoded))
}

/// Split a local destination at its first `?` or `#`: the path, then the suffix (empty
/// when there is none).
fn split_suffix(s: &str) -> (&str, &str) {
    s.split_at(s.find(['?', '#']).unwrap_or(s.len()))
}

/// Refuse an over-long value.
pub(crate) fn check_length(field: &'static str, s: &str) -> Result<(), InvalidInput> {
    if s.chars().count() > MAX_REDIRECT_CHARS {
        return Err(InvalidInput::new(
            field,
            format!("at most {MAX_REDIRECT_CHARS} characters"),
        ));
    }
    Ok(())
}

/// Whether `s` starts with `http://` or `https://`, case-insensitively.
pub(crate) fn has_web_scheme(s: &str) -> bool {
    let lower = s.get(..8).unwrap_or(s).to_ascii_lowercase();
    lower.starts_with("http://") || lower.starts_with("https://")
}

/// Percent-encode every non-ASCII byte of a `?query#fragment` suffix, leaving the
/// ASCII (including any escapes already typed) as it is.
fn encode_non_ascii(suffix: &str) -> String {
    let mut out = String::with_capacity(suffix.len());
    for b in suffix.bytes() {
        if b.is_ascii() {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests;
