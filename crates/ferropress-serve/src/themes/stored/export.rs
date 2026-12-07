//! Exporting a theme's changes back to git (`docs/design/theme-editing-surface.md`, section
//! 8.1): what a tree changed against the file base it sits on, as a git-style patch and as
//! the changed files, with the base the export was made against.
//!
//! [`StoredThemes::export`] reads one tree (live, the draft, or a revision) and its base in
//! one pass, so every part of a [`ThemeExport`] describes the same pair of trees even while
//! another writer publishes. The admin download and MCP's `export_theme_changes` serve it as
//! it is; the CLI writes the patch to a file, or the files into a folder
//! ([`ThemeExport::write_into`], in `export_folder`).
//!
//! **The base.** [`ThemeExport::base_hash`] is the tree hash of the folder the export applies
//! to: for a file theme, its recorded base (which is that folder's tree hash, section 2.1);
//! for a store-owned theme, which has no base, the hash of the empty tree, so the export
//! applies to an empty or absent folder and brings the whole theme into git.

use super::StoredThemes;
use super::diff::{FileDiffBody, FileStatus, file_diff_body};
use super::error::{Result, StoredThemeError};
use super::read::At;
use super::tree::Tree;

/// One changed path of an export.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportedFile {
    pub path: String,
    pub status: FileStatus,
    /// The file's bytes in the exported tree; `None` for a deleted file.
    pub content: Option<Vec<u8>>,
    /// Whether the file is UTF-8 text on every side present, so the patch carries it.
    /// A binary file is listed in the patch's header but has no hunks: take it from
    /// [`content`](Self::content) or a folder export.
    pub in_patch: bool,
}

impl ExportedFile {
    /// The content as text, if it is present and UTF-8.
    pub fn text(&self) -> Option<&str> {
        self.content
            .as_deref()
            .and_then(|b| std::str::from_utf8(b).ok())
    }
}

/// A theme's changes against its base: see the module docs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThemeExport {
    pub theme_id: String,
    /// What was exported.
    pub from: At,
    /// The revision exported: the live revision's number for [`At::Live`], `n` for
    /// [`At::Revision`], `None` for the draft.
    pub revision: Option<u64>,
    /// The tree hash of the exported tree: a folder holding the base with the export
    /// applied hashes to it.
    pub tree_hash: String,
    /// The tree hash of the folder the export applies to (module docs).
    pub base_hash: String,
    /// Every changed path, in path order.
    pub files: Vec<ExportedFile>,
    /// The git-style patch: a header naming the theme, the tree and the base (and any
    /// binary file it leaves out), then one `diff --git` section per text file, with paths
    /// relative to the theme folder, so `git apply` takes it in the folder and `git apply
    /// --directory=themes/<id>` from the repo root.
    pub patch: String,
}

impl ThemeExport {
    /// Whether the exported tree equals its base: nothing to export.
    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }
}

impl StoredThemes {
    /// What the tree as of `at` changed against the file base it sits on (module docs).
    /// Refused with `not_found` when the theme, the revision or the draft does not exist,
    /// and with `invalid_input` naming the file when bytes it needs are missing.
    pub async fn export(&self, theme_id: &str, at: At) -> Result<ThemeExport> {
        let (revision, tree, recorded_base) = self.tree_and_base(theme_id, at).await?;
        let base = self.base_tree(theme_id, &recorded_base).await?;
        let changes = tree.changes_from(&base);
        let mut files = Vec::new();
        let mut sections = Vec::new();
        for path in changes.paths() {
            let (old, new) = (base.get(&path), tree.get(&path));
            let status = match (old, new) {
                (None, Some(_)) => FileStatus::Added,
                (Some(_), None) => FileStatus::Deleted,
                (Some(_), Some(_)) => FileStatus::Modified,
                (None, None) => unreachable!("a changed path is on some side"),
            };
            let old_bytes = self.bytes_of(&path, old).await?;
            let new_bytes = self.bytes_of(&path, new).await?;
            let body = file_diff_body(&path, old, new, old_bytes.as_deref(), new_bytes.as_deref());
            let in_patch = match body {
                FileDiffBody::Patch(section) => {
                    sections.push(section);
                    true
                }
                FileDiffBody::Binary { .. } => false,
            };
            files.push(ExportedFile {
                path,
                status,
                content: new_bytes,
                in_patch,
            });
        }
        let mut export = ThemeExport {
            theme_id: theme_id.to_owned(),
            from: at,
            revision,
            tree_hash: tree.hash(),
            // A store-owned theme's recorded base is "": it applies to an empty folder.
            base_hash: base.hash(),
            files,
            patch: String::new(),
        };
        export.patch = header(&export) + &sections.concat();
        Ok(export)
    }

    /// The tree as of `at`, the revision it is (`None` for the draft), and the recorded
    /// base it sits on, from one read of the row that holds them.
    async fn tree_and_base(&self, theme_id: &str, at: At) -> Result<(Option<u64>, Tree, String)> {
        let number = match at {
            At::Draft => {
                let draft = self.draft(theme_id).await?.ok_or_else(|| {
                    StoredThemeError::NotFound(format!("theme {theme_id} has no draft"))
                })?;
                let base = draft.publish_base().to_owned();
                return Ok((None, draft.tree, base));
            }
            At::Live => {
                self.state(theme_id)
                    .await?
                    .ok_or_else(|| {
                        StoredThemeError::NotFound(format!(
                            "theme {theme_id} has no stored revisions"
                        ))
                    })?
                    .live
            }
            At::Revision(n) => n,
        };
        let revision = self.revision(theme_id, number).await?;
        Ok((Some(number), revision.tree, revision.base_hash))
    }
}

/// The patch's header. `git apply` skips everything before the first `diff --git` line, so
/// the header is read by people and tools, never applied. No header line starts with `diff`,
/// `---`, `+++` or `@@`.
fn header(export: &ThemeExport) -> String {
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
         tree: {}\n\
         base: {}\n",
        export.theme_id, export.tree_hash, export.base_hash
    );
    let binary: Vec<&ExportedFile> = export.files.iter().filter(|f| !f.in_patch).collect();
    if !binary.is_empty() {
        out.push_str("binary files, not in this patch (export them as files):\n");
        for file in binary {
            out.push_str(&format!("  {} ({})\n", file.path, file.status.as_str()));
        }
    }
    if export.files.is_empty() {
        out.push_str("no changes: the tree equals its base\n");
    }
    out.push('\n');
    out
}
