//! The checks a draft write runs before anything is committed, and the per-theme limits
//! every stored tree is held to ([`check_tree`]).
//!
//! The limits of `docs/design/theme-editing.md` section 4.5 live in one place, the gate's
//! step 1 ([`check_file`] for each file, [`check_asset_totals`] for the tree); a write runs
//! them so a bad file is refused at once rather than at publish. This module adds only the
//! rules a write has and a tree does not:
//!
//! - one write changes at most [`MAX_FILES_PER_WRITE`] files;
//! - a text asset (`css js mjs map json txt svg`) must be UTF-8 (the gate checks that only
//!   for `theme.toml` and the templates, since an asset may be binary);
//! - a binary asset (an image or a font) must start with its format's signature
//!   (`signature`), so a file named `.png` holds a PNG.
//!
//! Binary assets are stored like every other file, as content-addressed blobs (section 2.2).

use super::error::{Result, StoredThemeError};
use super::signature::signature_issue;
use super::tree::Tree;
use crate::themes::files::{check_page_template_count, check_tree_path};
use crate::themes::gate::{
    BINARY_ASSET_TYPES, Issue, TEXT_ASSET_TYPES, asset_extension, check_asset_totals, check_file,
};

/// The most files one write call may change.
pub const MAX_FILES_PER_WRITE: usize = 200;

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

/// Why a write may not store `bytes` at `path`: the gate's per-file limits, then the
/// write's own rules for text and binary assets (module docs). Empty when it may.
pub fn check_written_file(path: &str, bytes: &[u8]) -> Vec<Issue> {
    let mut issues = check_file(path, bytes);
    let Some(ext) = asset_extension(path) else {
        return issues;
    };
    if TEXT_ASSET_TYPES.contains(&ext.as_str()) {
        if std::str::from_utf8(bytes).is_err() {
            issues.push(
                Issue::error("text-encoding", format!("{path} is not valid UTF-8 text"))
                    .in_file(path, None),
            );
        }
    } else if BINARY_ASSET_TYPES.contains(&ext.as_str()) {
        issues.extend(signature_issue(path, &ext, bytes));
    }
    issues
}

/// Why a tree is past the per-theme limits, from its recorded sizes: its assets, and its
/// page template files (the same count a loaded tree is held to, so a tree that passes can
/// always be read back). Every problem is listed, so a caller sees all of them at once;
/// empty when the tree is within them.
pub fn tree_problems(tree: &Tree) -> Vec<Issue> {
    let assets: Vec<_> = tree
        .iter()
        .filter(|(p, _)| asset_extension(p).is_some())
        .collect();
    let total: u64 = assets.iter().map(|(_, e)| e.size).sum();
    let mut problems = check_asset_totals(assets.len(), total);
    if let Err(message) = check_page_template_count(tree.iter().map(|(p, _)| p)) {
        problems.push(Issue::error("page-template-count", message));
    }
    problems
}

/// Refuse a tree past the per-theme limits ([`tree_problems`]) with `invalid_input`.
///
/// Every stored tree a theme is later read back from passes this: a draft row is only ever
/// staged through `super::draft::stage_draft`, which runs it, and a revision only through
/// [`commit_revision`](super::StoredThemes::commit_revision), which runs it too.
pub fn check_tree(tree: &Tree) -> Result<()> {
    refuse_past_limits(tree, "the theme would exceed its limits")
}

/// [`check_tree`] with the caller's own `message`, for an operation whose refusal should say
/// what to do about it (a rebase, a revert).
pub fn refuse_past_limits(tree: &Tree, message: &str) -> Result<()> {
    let problems = tree_problems(tree);
    if problems.is_empty() {
        return Ok(());
    }
    Err(StoredThemeError::InvalidInput {
        message: message.to_owned(),
        field: None,
        problems,
    })
}
