//! The export's files form as a zip archive (`docs/design/theme-editing-surface.md`, section
//! 8.1, and section 9, P3): the admin's "Export changes" download and MCP's
//! `export_theme_changes` with `format: "zip"`.
//!
//! Two scopes ([`ZipScope`]):
//! - **changes:** the files the tree added or modified against the file base it sits on,
//!   the same set as [`StoredThemes::export`]. A zip cannot delete, so the deleted paths are
//!   listed in the archive's comment and in [`ZipExport::deleted`]; the patch, or the CLI's
//!   `--into`, carries deletions.
//! - **theme:** every file of the tree, a complete theme folder, which a zip import on any
//!   site takes back to the same tree hash.
//!
//! Every entry sits under one folder named after the theme id, so unzipping the archive in
//! a site's themes dir lands it in `themes/<id>/`. The archive comment says what it is:
//! theme, state, tree hash, base hash, scope and the deleted paths. Packing is reproducible
//! ([`crate::themes::archive::pack`]).

use super::StoredThemes;
use super::error::{Result, StoredThemeError};
use super::read::At;
use crate::themes::archive::pack;

/// Which files a zip export holds (module docs).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ZipScope {
    /// The files changed against the base (deletions listed in the comment).
    Changes,
    /// Every file of the tree.
    Theme,
}

impl ZipScope {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Changes => "changes",
            Self::Theme => "theme",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "changes" => Some(Self::Changes),
            "theme" => Some(Self::Theme),
            _ => None,
        }
    }
}

/// A zip export (module docs).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ZipExport {
    pub theme_id: String,
    pub from: At,
    /// The revision exported: live's number, `n`, or `None` for the draft.
    pub revision: Option<u64>,
    pub scope: ZipScope,
    /// The exported tree's hash.
    pub tree_hash: String,
    /// The tree hash of the folder a changes archive applies to (as for the patch: a file
    /// theme's base, or the empty tree for a store-owned theme).
    pub base_hash: String,
    /// The paths in the archive, relative to the theme folder, in path order.
    pub paths: Vec<String>,
    /// The paths the tree deleted against its base (scope changes only; empty for theme).
    pub deleted: Vec<String>,
    /// The archive.
    pub bytes: Vec<u8>,
}

impl StoredThemes {
    /// The tree as of `at` as a zip archive of `scope` (module docs). Refused as
    /// [`export`](Self::export) is: `not_found` for a missing theme, revision or draft, and
    /// `invalid_input` naming the file when its bytes are missing.
    pub async fn export_zip(&self, theme_id: &str, at: At, scope: ZipScope) -> Result<ZipExport> {
        let (revision, tree, recorded_base) = self.tree_and_base(theme_id, at).await?;
        let base = self.base_tree(theme_id, &recorded_base).await?;
        let (paths, deleted): (Vec<String>, Vec<String>) = match scope {
            ZipScope::Theme => (tree.iter().map(|(p, _)| p.to_owned()).collect(), Vec::new()),
            ZipScope::Changes => tree
                .changes_from(&base)
                .paths()
                .into_iter()
                .partition(|p| tree.get(p).is_some()),
        };
        let mut files = Vec::with_capacity(paths.len());
        for path in &paths {
            let bytes = self
                .bytes_of(path, tree.get(path))
                .await?
                .expect("an exported path is in the tree");
            files.push((path.clone(), bytes));
        }
        let mut export = ZipExport {
            theme_id: theme_id.to_owned(),
            from: at,
            revision,
            scope,
            tree_hash: tree.hash(),
            base_hash: base.hash(),
            paths,
            deleted,
            bytes: Vec::new(),
        };
        export.bytes = pack(
            files.iter().map(|(p, b)| (p.as_str(), b.as_slice())),
            Some(theme_id),
            &comment(&export),
        )
        .map_err(|e| StoredThemeError::invalid(e.to_string()))?;
        Ok(export)
    }
}

/// The archive's comment: what it is, for people and tools.
fn comment(export: &ZipExport) -> String {
    let from = match export.from {
        At::Draft => "the draft".to_owned(),
        At::Live => format!(
            "live revision {}",
            export.revision.expect("a live export names its revision")
        ),
        At::Revision(n) => format!("revision {n}"),
    };
    let mut out = format!(
        "Ferropress theme export\n\
         theme: {}\n\
         from: {from}\n\
         scope: {}\n\
         tree: {}\n\
         base: {}\n",
        export.theme_id,
        export.scope.as_str(),
        export.tree_hash,
        export.base_hash
    );
    if export.scope == ZipScope::Changes {
        if export.paths.is_empty() && export.deleted.is_empty() {
            out.push_str("no changes: the tree equals its base\n");
        }
        for path in &export.deleted {
            out.push_str(&format!("deleted: {path}\n"));
        }
    }
    out
}
