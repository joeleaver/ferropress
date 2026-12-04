//! The rules of a [`Redirect`](crate::entity::redirect::Redirect) row: what a
//! `from_path`, a `to_path` and a `status_code` may be, the one canonical form
//! each is stored in, and how a request path is matched against them.
//!
//! Three callers share this module, so none can disagree with another:
//!   * the admin Redirects API (`ferropress-http`), which validates what a site
//!     owner types before writing a row;
//!   * the live redirect table (`ferropress-serve::redirects`), which keys stored rows
//!     with [`normalize_path`] and request paths with [`lookup_key`], and builds each
//!     `Location` header with [`Destination::location`];
//!   * the wasm admin SPA, which runs the same validators for inline errors before
//!     a save is sent.
//!
//! ## Canonical forms
//!
//! Paths are stored **decoded**, as slugs are (`/café`, never `/caf%C3%A9`), with one
//! leading `/` and no trailing `/` ([`normalize_path`]). A browser sends a request
//! path encoded, so [`lookup_key`] decodes it ONCE before matching. A stored source is
//! already decoded, so it is keyed with [`normalize_path`] alone: decoding it again
//! would turn a stored `/a%41` (requested as `/a%2541`) into `/aA`. A local `Location`
//! is re-encoded with [`crate::encode_path`]. An off-site destination is stored as the
//! `url` crate serializes it (already encoded, ASCII host).
//!
//! A source is matched on its path only: it carries no query or fragment. A local
//! destination may carry both; they pass through to the `Location` verbatim
//! (non-ASCII bytes percent-encoded).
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
pub use origin::{MANUAL_FIELD, RedirectOrigin};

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
/// `"/about/team"`. Does not decode: this is the key of a STORED path, which is already
/// decoded; a request path is keyed with [`lookup_key`].
pub fn normalize_path(path: &str) -> String {
    let trimmed = path.trim_matches('/');
    if trimmed.is_empty() {
        "/".to_owned()
    } else {
        format!("/{trimmed}")
    }
}

/// The key a REQUEST path is looked up under: percent-decoded once, then
/// [`normalize_path`]ed, so `/caf%C3%A9/` finds the row stored as `/café`. A path
/// whose escapes don't decode to UTF-8 is keyed as sent (it can match no stored row,
/// which are all valid UTF-8, unless one was stored that way verbatim).
///
/// Only for a path as a browser sends it: a stored source is already decoded and is
/// keyed with [`normalize_path`].
pub fn lookup_key(request_path: &str) -> String {
    match percent_decode_str(request_path).decode_utf8() {
        Ok(decoded) => normalize_path(&decoded),
        Err(_) => normalize_path(request_path),
    }
}

/// Check the path a redirect is FROM and return its stored form. It must be a local
/// absolute path (`/old-page`), not the site root, with no query, fragment,
/// whitespace, empty segment or `.`/`..` segment. Percent-escapes are decoded and a
/// trailing `/` dropped, so `/wp/sms-opt-in/` is stored as `/wp/sms-opt-in`.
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
    /// A path on this site. `path` is canonical (decoded, normalized); `suffix` is
    /// the `?query` and/or `#fragment` typed after it (empty when none).
    Local { path: String, suffix: String },
    /// An absolute `http(s)` URL on another site, as the `url` crate serializes it.
    External(String),
}

impl Destination {
    /// The stored `to_path` value.
    pub fn stored(&self) -> String {
        match self {
            Destination::Local { path, suffix } => format!("{path}{suffix}"),
            Destination::External(url) => url.clone(),
        }
    }

    /// The canonical local path, when the destination is on this site.
    pub fn local_path(&self) -> Option<&str> {
        match self {
            Destination::Local { path, .. } => Some(path),
            Destination::External(_) => None,
        }
    }

    /// The `Location` header value: a local path percent-encoded (its suffix with
    /// any non-ASCII byte encoded), an external URL as stored.
    pub fn location(&self) -> String {
        match self {
            Destination::Local { path, suffix } => {
                format!("{}{}", crate::encode_path(path), encode_non_ascii(suffix))
            }
            Destination::External(url) => url.clone(),
        }
    }

    /// Read a STORED `to_path` (for serving, and for the loop and repoint checks). It is
    /// already canonical, so it is split and normalized but never decoded again: a stored
    /// `/a%41` (typed as `/a%2541`) stays `/a%41`. A row from before these rules (or written
    /// by hand) that is neither a local path nor an `http(s)` URL with a host is served as
    /// the local path it normalizes to, as the table always has, which can never leave the
    /// site.
    pub fn from_stored(stored: &str) -> Destination {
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
                path: normalize_path(path),
                suffix: suffix.to_owned(),
            };
        }
        Destination::Local {
            path: normalize_path(stored),
            suffix: String::new(),
        }
    }

    /// What to put back in the form field when a stored destination is edited: the text
    /// that [`parse_destination`] reads back as exactly this destination. A local path is
    /// stored decoded, so it is written as [`source_as_typed`] writes a source (each `%`,
    /// whitespace, control character, `?` and `#` escaped); the suffix and an off-site URL
    /// were stored as typed.
    pub fn as_typed(&self) -> String {
        match self {
            Destination::Local { path, suffix } => format!("{}{suffix}", source_as_typed(path)),
            Destination::External(url) => url.clone(),
        }
    }

    /// This destination with its local path moved from `old` to `new` (both canonical),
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

/// What to put back in the form field when a stored source (or local path) is edited: the
/// stored, decoded form with every character the field rules would refuse or read
/// differently written as its `%` escape, so [`validate_source`] decodes it back to exactly
/// the stored value. That is each `%` (`/a%41` is shown as `/a%2541`, not as `/a%41`,
/// which would be saved as `/aA`), each whitespace or control character (`/my old page` is
/// shown as `/my%20old%20page`, since a typed space is refused), and `?` and `#` (which
/// would otherwise start a query or fragment). Everything else, non-ASCII included, is
/// shown as stored.
pub fn source_as_typed(stored: &str) -> String {
    let mut typed = String::with_capacity(stored.len());
    for c in stored.chars() {
        if c == '%' || c == '?' || c == '#' || c.is_whitespace() || c.is_control() {
            let mut utf8 = [0; 4];
            for b in c.encode_utf8(&mut utf8).bytes() {
                typed.push_str(&format!("%{b:02X}"));
            }
        } else {
            typed.push(c);
        }
    }
    typed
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
/// keyed by its canonical `from_path`) back to `from`. The error names the circle.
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

/// Validate and canonicalize a local path (`raw` starts with one `/`, has no query
/// or fragment): no whitespace or control character, escapes that decode to UTF-8,
/// no empty or `.`/`..` segment. Returns the decoded, [`normalize_path`]ed form.
fn local_path(field: &'static str, raw: &str) -> Result<String, InvalidInput> {
    let err = |m: &str| InvalidInput::new(field, m);
    if !raw.starts_with('/') || raw.starts_with("//") {
        return Err(err("a path starts with a single /"));
    }
    if raw.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(err("a path can't contain spaces (write %20)"));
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
    Ok(normalize_path(&decoded))
}

/// Split a local destination at its first `?` or `#`: the path, then the suffix (empty
/// when there is none).
fn split_suffix(s: &str) -> (&str, &str) {
    s.split_at(s.find(['?', '#']).unwrap_or(s.len()))
}

/// Refuse an over-long value.
fn check_length(field: &'static str, s: &str) -> Result<(), InvalidInput> {
    if s.chars().count() > MAX_REDIRECT_CHARS {
        return Err(InvalidInput::new(
            field,
            format!("at most {MAX_REDIRECT_CHARS} characters"),
        ));
    }
    Ok(())
}

/// Whether `s` starts with `http://` or `https://`, case-insensitively.
fn has_web_scheme(s: &str) -> bool {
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
