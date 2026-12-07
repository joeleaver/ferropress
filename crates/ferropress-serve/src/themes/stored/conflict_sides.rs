//! The three versions of each conflicted file (`docs/design/theme-editing-surface.md`,
//! section 6.1, "Conflicts after a deploy"): the base both sides started from, ours and
//! theirs, with their bytes, so a person can see the three side by side and an agent can
//! merge them by hand.
//!
//! Two sources, one entry per path:
//! - **The draft's open conflicts** (a rebase or an `edits_only` revert recorded them), where
//!   ours is the draft's version when it was rebased: live's edits plus the draft's own.
//! - **The pending deploy's conflicts** the draft does not hold open (not brought in yet, or
//!   resolved already), where ours is live's version. A resolved conflict stays listed while
//!   the deploy waits, so its side can still be changed knowing all three versions.

use std::collections::BTreeSet;

use super::StoredThemes;
use super::blobs::read_entry;
use super::error::Result;
use super::merge::FileConflict;
use super::read::FileAt;
use super::tree::TreeEntry;

/// Where a conflict comes from (module docs).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConflictOrigin {
    /// Held open in the draft, to resolve before it publishes.
    Draft,
    /// Raised by the waiting deploy against live, and not open in the draft.
    Deploy,
}

impl ConflictOrigin {
    pub fn as_str(self) -> &'static str {
        match self {
            ConflictOrigin::Draft => "draft",
            ConflictOrigin::Deploy => "deploy",
        }
    }
}

/// One conflicted path with each side's file, `None` where the side lacks the path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConflictSides {
    pub path: String,
    pub origin: ConflictOrigin,
    pub base: Option<FileAt>,
    pub ours: Option<FileAt>,
    pub theirs: Option<FileAt>,
}

impl StoredThemes {
    /// Every conflicted path of `theme_id`, in path order, with the bytes of its base, ours
    /// and theirs (module docs). Empty when nothing conflicts.
    pub async fn conflict_sides(&self, theme_id: &str) -> Result<Vec<ConflictSides>> {
        let mut found: Vec<(ConflictOrigin, FileConflict)> = Vec::new();
        if let Some(draft) = self.draft(theme_id).await? {
            found.extend(
                draft
                    .conflict_list()?
                    .into_iter()
                    .map(|c| (ConflictOrigin::Draft, c)),
            );
        }
        let open: BTreeSet<String> = found.iter().map(|(_, c)| c.path.clone()).collect();
        if let Some(pending) = self.pending_rebase(theme_id).await? {
            found.extend(
                pending
                    .conflicts()
                    .iter()
                    .filter(|c| !open.contains(&c.path))
                    .map(|c| (ConflictOrigin::Deploy, c.clone())),
            );
        }
        found.sort_by(|a, b| a.1.path.cmp(&b.1.path));
        let mut out = Vec::with_capacity(found.len());
        for (origin, conflict) in found {
            out.push(ConflictSides {
                base: self.side(&conflict.path, conflict.base.as_ref()).await?,
                ours: self.side(&conflict.path, conflict.ours.as_ref()).await?,
                theirs: self.side(&conflict.path, conflict.theirs.as_ref()).await?,
                path: conflict.path,
                origin,
            });
        }
        Ok(out)
    }

    /// The file `entry` names at `path`, read and checked.
    async fn side(&self, path: &str, entry: Option<&TreeEntry>) -> Result<Option<FileAt>> {
        let Some(entry) = entry else {
            return Ok(None);
        };
        Ok(Some(FileAt {
            path: path.to_owned(),
            sha256: entry.sha256.clone(),
            size: entry.size,
            bytes: read_entry(self.blobs.as_ref(), path, entry).await?,
        }))
    }
}
