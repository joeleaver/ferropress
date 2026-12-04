//! The limits on stored theme files (`docs/design/theme-editing.md`, section 4.5), checked
//! on every write before anything is committed.
//!
//! P1 stores **text files only**: `theme.toml`, the templates, and text assets. Binary
//! assets (images, fonts) are admitted types for stored themes, but writing them arrives
//! with P2's upload paths; until then a write of one is refused with that reason, and a
//! draft keeps the binary files its live revision already had (by reference to their
//! blobs) untouched.

use super::error::{Result, StoredThemeError};
use super::gate::{Problem, Severity};
use super::tree::Tree;
use crate::themes::assets::{ASSETS_DIR, MAX_ASSET_BYTES, MAX_ASSET_FILES, MAX_THEME_ASSET_BYTES};
use crate::themes::files::check_tree_path;

/// The most bytes a template or `theme.toml` may hold.
pub const MAX_TEXT_FILE_BYTES: u64 = 1024 * 1024;

/// The most files one write call may change.
pub const MAX_FILES_PER_WRITE: usize = 200;

/// Every asset type a stored theme may hold (Q6: no `.html` or `.xml`, which would be pages
/// on the site's own origin).
pub const STORED_ASSET_EXTENSIONS: [&str; 18] = [
    "css", "js", "mjs", "map", "json", "txt", "svg", "png", "jpg", "jpeg", "gif", "webp", "avif",
    "ico", "woff", "woff2", "ttf", "otf",
];

/// The asset types P1 writes, as UTF-8 text.
pub const TEXT_ASSET_EXTENSIONS: [&str; 7] = ["css", "js", "mjs", "map", "json", "txt", "svg"];

/// Refuse a write call that changes more than [`MAX_FILES_PER_WRITE`] files.
pub fn check_write_count(count: usize) -> Result<()> {
    if count > MAX_FILES_PER_WRITE {
        return Err(StoredThemeError::invalid(format!(
            "one write may change at most {MAX_FILES_PER_WRITE} files; this one changes {count}"
        )));
    }
    Ok(())
}

/// Refuse a path that is not part of a theme tree (section 4.5, "Paths").
pub fn check_path(path: &str) -> Result<()> {
    check_tree_path(path).map_err(|why| StoredThemeError::invalid_path(path, why))
}

/// Refuse a file a P1 write may not store: a bad path, a type stored themes never hold, a
/// binary type (P2), text that is not UTF-8, or a file over its size limit.
pub fn check_text_file(path: &str, bytes: &[u8]) -> Result<()> {
    check_path(path)?;
    let size = bytes.len() as u64;
    let limit = match asset_extension(path) {
        None => MAX_TEXT_FILE_BYTES,
        Some(ext) if TEXT_ASSET_EXTENSIONS.contains(&ext.as_str()) => MAX_ASSET_BYTES,
        Some(ext) if STORED_ASSET_EXTENSIONS.contains(&ext.as_str()) => {
            return Err(StoredThemeError::invalid_path(
                path,
                format!(
                    "{path}: .{ext} is a binary asset; this version edits text files only \
                     ({})",
                    TEXT_ASSET_EXTENSIONS.join(", ")
                ),
            ));
        }
        Some(ext) => {
            return Err(StoredThemeError::invalid_path(
                path,
                format!(
                    "{path}: {} is not an asset type a stored theme may hold (allowed: {})",
                    if ext.is_empty() {
                        "a file with no extension".to_owned()
                    } else {
                        format!(".{ext}")
                    },
                    STORED_ASSET_EXTENSIONS.join(", ")
                ),
            ));
        }
    };
    if size > limit {
        return Err(StoredThemeError::invalid_path(
            path,
            format!("{path} is {size} bytes; the limit is {limit}"),
        ));
    }
    if std::str::from_utf8(bytes).is_err() {
        return Err(StoredThemeError::invalid_path(
            path,
            format!("{path} is not valid UTF-8 text"),
        ));
    }
    Ok(())
}

/// Refuse a tree past the per-theme asset caps (section 4.5, "Asset size": the loader's own
/// limits). Every problem is listed, so a caller sees all of them at once.
pub fn check_tree(tree: &Tree) -> Result<()> {
    let assets: Vec<_> = tree
        .iter()
        .filter(|(p, _)| asset_extension(p).is_some())
        .collect();
    let total: u64 = assets.iter().map(|(_, e)| e.size).sum();
    let mut problems = Vec::new();
    if assets.len() > MAX_ASSET_FILES {
        problems.push(limit_problem(format!(
            "the theme would hold {} assets; at most {MAX_ASSET_FILES} are allowed",
            assets.len()
        )));
    }
    if total > MAX_THEME_ASSET_BYTES {
        problems.push(limit_problem(format!(
            "the theme's assets would be {total} bytes in total; the limit is \
             {MAX_THEME_ASSET_BYTES}"
        )));
    }
    if problems.is_empty() {
        return Ok(());
    }
    Err(StoredThemeError::InvalidInput {
        message: "the theme would exceed its size limits".to_owned(),
        field: None,
        problems,
    })
}

fn limit_problem(message: String) -> Problem {
    Problem {
        check: "limits".to_owned(),
        path: None,
        line: None,
        message,
        severity: Severity::Error,
    }
}

/// For a path under `assets/`, its extension in lowercase (`""` if it has none); `None` for
/// the manifest and the templates.
fn asset_extension(path: &str) -> Option<String> {
    let rel = path.strip_prefix(ASSETS_DIR)?.strip_prefix('/')?;
    let name = rel.rsplit('/').next().unwrap_or(rel);
    Some(
        name.rsplit_once('.')
            .map(|(_, ext)| ext.to_ascii_lowercase())
            .unwrap_or_default(),
    )
}
