//! The checks a draft write runs before anything is committed.
//!
//! The limits of `docs/design/theme-editing.md` section 4.5 live in one place, the gate's
//! step 1 ([`check_file`] for each file, [`check_asset_totals`] for the tree); a write runs
//! them so a bad file is refused at once rather than at publish. This module adds only the
//! rules a write has and a tree does not:
//!
//! - one write changes at most [`MAX_FILES_PER_WRITE`] files;
//! - P1 stores **text files only**: `theme.toml`, the templates, and text assets. Binary
//!   assets (images, fonts) are types a stored theme may hold, but writing them arrives with
//!   P2's upload paths; until then a write of one is refused with that reason, and a draft
//!   keeps the binary files its live revision already had (by reference to their blobs)
//!   untouched. A text asset must be UTF-8 (the gate checks that only for `theme.toml` and
//!   the templates, since an asset may be binary).

use super::error::{Result, StoredThemeError};
use super::tree::Tree;
use crate::themes::assets::ASSETS_DIR;
use crate::themes::files::check_tree_path;
use crate::themes::gate::{Issue, STORED_ASSET_TYPES, check_asset_totals, check_file};

/// The most files one write call may change.
pub const MAX_FILES_PER_WRITE: usize = 200;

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

/// Why a P1 write may not store `bytes` at `path`: the gate's per-file limits, then the
/// write's own text-only rule. Empty when it may.
pub fn check_written_file(path: &str, bytes: &[u8]) -> Vec<Issue> {
    let mut issues = check_file(path, bytes);
    let Some(ext) = asset_extension(path) else {
        return issues;
    };
    if TEXT_ASSET_EXTENSIONS.contains(&ext.as_str()) {
        if std::str::from_utf8(bytes).is_err() {
            issues.push(
                Issue::error("text-encoding", format!("{path} is not valid UTF-8 text"))
                    .in_file(path, None),
            );
        }
    } else if STORED_ASSET_TYPES.contains(&ext.as_str()) {
        issues.push(
            Issue::error(
                "binary-asset",
                format!(
                    "{path}: .{ext} is a binary asset; this version edits text files only ({})",
                    TEXT_ASSET_EXTENSIONS.join(", ")
                ),
            )
            .in_file(path, None),
        );
    }
    issues
}

/// Refuse a tree past the per-theme asset limits, from its recorded sizes. Every problem is
/// listed, so a caller sees all of them at once.
pub fn check_tree(tree: &Tree) -> Result<()> {
    let assets: Vec<_> = tree
        .iter()
        .filter(|(p, _)| asset_extension(p).is_some())
        .collect();
    let total: u64 = assets.iter().map(|(_, e)| e.size).sum();
    let problems = check_asset_totals(assets.len(), total);
    if problems.is_empty() {
        return Ok(());
    }
    Err(StoredThemeError::InvalidInput {
        message: "the theme would exceed its size limits".to_owned(),
        field: None,
        problems,
    })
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
