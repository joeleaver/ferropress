//! Site files: files a site owner publishes at a path of their own choosing, such as a
//! standalone tool page at `/tool.html`, a verification file at `/google1234.html` or
//! `/.well-known/security.txt`.
//!
//! A site moved onto Ferropress may have files that lived outside its old CMS and must keep
//! answering at the same URL. A site file is uploaded in the admin or over MCP, stored as
//! one [`SITE_FILE_TYPE`] row (its path, type, size and digest) and its bytes in the blob
//! store, and served at exactly its path. It lives in the store and the blob store, so
//! backing those up backs it up.
//!
//! This module holds what both sides of the wire share: the path grammar
//! ([`validate_path`]), the allowed types ([`kind_of`]) and the limits. The claim rules
//! (what else may not hold a site file's path, and the other way round) are the admin
//! service's, in `ferropress-http`; serving is the HTTP fallback's. `docs/site-files.md` is
//! the site owner's reference.
//!
//! ## Paths
//!
//! A path is absolute, at most [`MAX_PATH_BYTES`] long and [`MAX_SEGMENTS`] segments deep,
//! and made only of ASCII letters, digits and `-`, `_`, `.`, `~` between its `/`s, so it is
//! the same text percent-encoded or not and needs no escaping anywhere. No segment is empty,
//! `.` or `..`, and none starts with `.`, except a first segment `.well-known` (RFC 8615).
//! Its last segment ends with one of the allowed extensions ([`kind_of`]), which says what
//! type the file is served as. Case is kept and matters, as on any static file server:
//! `/Tool.html` and `/tool.html` are two paths. The extension is matched case-insensitively.
//!
//! ## Types
//!
//! The extension alone decides the `Content-Type` a file is served with (with
//! `X-Content-Type-Options: nosniff`, so a browser never second-guesses it); the bytes are
//! never sniffed into another type. A text type must be valid UTF-8, since it is served
//! with `charset=utf-8`.

use crate::input::InvalidInput;

/// The field key the validators name in an [`InvalidInput`].
pub const PATH_FIELD: &str = "path";
/// The field key a refused file names.
pub const FILE_FIELD: &str = "file";

/// The longest path, in bytes.
pub const MAX_PATH_BYTES: usize = 200;
/// The most segments a path may have (`/a/b/c.html` has three).
pub const MAX_SEGMENTS: usize = 8;
/// The largest file, in bytes: the media upload cap, so both upload routes agree.
pub const MAX_FILE_BYTES: usize = 25 * 1024 * 1024;
/// The most site files one site may hold. The live serving table holds one small entry per
/// file and is reloaded whole on each change, so the count is bounded; a site that needs
/// more is hosting a static site, which is the host's job.
pub const MAX_FILES: usize = 1000;
/// The blob-store namespace site files' bytes are written under (`site-files/<uuid>`).
pub const BLOB_PREFIX: &str = "site-files/";

/// The one hidden segment a path may start with (RFC 8615's well-known URIs).
const WELL_KNOWN: &str = ".well-known";

/// What a site file is served as.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileKind {
    /// The `Content-Type` it is served with.
    pub content_type: &'static str,
    /// Whether it is text, so it must be valid UTF-8.
    pub text: bool,
}

const fn text(content_type: &'static str) -> FileKind {
    FileKind {
        content_type,
        text: true,
    }
}

const fn binary(content_type: &'static str) -> FileKind {
    FileKind {
        content_type,
        text: false,
    }
}

/// Every allowed extension (lower case) and what it is served as.
pub const KINDS: &[(&str, FileKind)] = &[
    ("html", text("text/html; charset=utf-8")),
    ("htm", text("text/html; charset=utf-8")),
    ("css", text("text/css; charset=utf-8")),
    ("js", text("text/javascript; charset=utf-8")),
    ("mjs", text("text/javascript; charset=utf-8")),
    ("json", text("application/json")),
    ("map", text("application/json")),
    ("webmanifest", text("application/manifest+json")),
    ("txt", text("text/plain; charset=utf-8")),
    ("csv", text("text/csv; charset=utf-8")),
    ("xml", text("application/xml")),
    ("svg", text("image/svg+xml")),
    ("png", binary("image/png")),
    ("jpg", binary("image/jpeg")),
    ("jpeg", binary("image/jpeg")),
    ("gif", binary("image/gif")),
    ("webp", binary("image/webp")),
    ("avif", binary("image/avif")),
    ("ico", binary("image/x-icon")),
    ("pdf", binary("application/pdf")),
    ("woff", binary("font/woff")),
    ("woff2", binary("font/woff2")),
    ("wasm", binary("application/wasm")),
];

/// What a file at `path` is served as, by its last segment's extension; `None` when the
/// extension isn't one of [`KINDS`] (or there is none).
pub fn kind_of(path: &str) -> Option<FileKind> {
    let last = path.rsplit('/').next()?;
    let (stem, ext) = last.rsplit_once('.')?;
    if stem.is_empty() {
        return None;
    }
    let ext = ext.to_ascii_lowercase();
    KINDS
        .iter()
        .find(|(known, _)| *known == ext)
        .map(|(_, kind)| *kind)
}

/// The allowed extensions, comma-separated, for messages and docs.
pub fn allowed_extensions() -> String {
    KINDS
        .iter()
        .map(|(ext, _)| format!(".{ext}"))
        .collect::<Vec<_>>()
        .join(", ")
}

fn segment_char_ok(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '~')
}

/// Check a typed path and return it as stored: surrounding whitespace trimmed and a missing
/// leading `/` added; nothing else is rewritten (see the [module docs](self) for the
/// grammar). The returned path is also its request form: it holds nothing a URL escapes.
pub fn validate_path(raw: &str) -> Result<String, InvalidInput> {
    let err = |m: String| InvalidInput::new(PATH_FIELD, m);
    let typed = raw.trim();
    if typed.is_empty() {
        return Err(err(
            "enter the path the file is served at, such as /tool.html".to_owned(),
        ));
    }
    if typed.contains("://") {
        return Err(err(
            "enter only the path, starting with / (this site's own address is implied)".to_owned(),
        ));
    }
    let path = if typed.starts_with('/') {
        typed.to_owned()
    } else {
        format!("/{typed}")
    };
    if path.len() > MAX_PATH_BYTES {
        return Err(err(format!(
            "a path can be at most {MAX_PATH_BYTES} characters long"
        )));
    }
    let segments: Vec<&str> = path[1..].split('/').collect();
    if segments.len() > MAX_SEGMENTS {
        return Err(err(format!(
            "a path can be at most {MAX_SEGMENTS} folders deep"
        )));
    }
    for (i, segment) in segments.iter().enumerate() {
        if segment.is_empty() {
            return Err(err(if i + 1 == segments.len() {
                "a path names a file, so it can't end with /".to_owned()
            } else {
                "a path can't have an empty folder (//)".to_owned()
            }));
        }
        if let Some(bad) = segment.chars().find(|c| !segment_char_ok(*c)) {
            return Err(err(format!(
                "{bad:?} can't be used in a path: use letters, digits, -, _, . and ~"
            )));
        }
        if segment.starts_with('.') && !(i == 0 && *segment == WELL_KNOWN && segments.len() > 1) {
            return Err(err(format!(
                "{segment:?}: a folder or file name can't start with . (except a first folder .well-known)"
            )));
        }
    }
    if kind_of(&path).is_none() {
        return Err(err(format!(
            "the file name must end with one of the allowed extensions: {}",
            allowed_extensions()
        )));
    }
    Ok(path)
}

/// Check a file's bytes against the type its path names: at most [`MAX_FILE_BYTES`], and
/// valid UTF-8 if it is text. Returns what it is served as.
pub fn validate_bytes(path: &str, bytes: &[u8]) -> Result<FileKind, InvalidInput> {
    let kind = kind_of(path).ok_or_else(|| {
        InvalidInput::new(
            PATH_FIELD,
            format!(
                "the file name must end with one of the allowed extensions: {}",
                allowed_extensions()
            ),
        )
    })?;
    if bytes.len() > MAX_FILE_BYTES {
        return Err(InvalidInput::new(
            FILE_FIELD,
            format!("the file is too large (at most {MAX_FILE_BYTES} bytes)"),
        ));
    }
    if kind.text && std::str::from_utf8(bytes).is_err() {
        return Err(InvalidInput::new(
            FILE_FIELD,
            "this is a text type, and the file isn't valid UTF-8: save it as UTF-8 and upload it again",
        ));
    }
    Ok(kind)
}

#[cfg(test)]
#[path = "site_files_tests.rs"]
mod tests;
