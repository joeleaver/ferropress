//! The three versions of each conflicted file (`docs/design/theme-editing-surface.md`,
//! section 6.1, "Conflicts after a deploy"): the base both sides started from, ours and
//! theirs, with their bytes, so a person can see the three side by side and an agent can
//! merge them by hand.
//!
//! Two sources, one entry per path:
//! - **The draft's conflicts** (a rebase or an `edits_only` revert recorded them), where ours
//!   is the draft's version when it was rebased: live's edits plus the draft's own. Open ones
//!   first, then the ones resolved in the draft, with how: the draft keeps a resolved
//!   conflict's sides until it publishes, so its side can be changed back exactly, the
//!   draft's own version included (`super::resolutions`).
//! - **The pending deploy's conflicts** the draft does not hold (not brought in yet), where
//!   ours is live's version.

use std::collections::BTreeSet;

use super::StoredThemes;
use super::blobs::read_entry;
use super::error::Result;
use super::merge::FileConflict;
use super::read::FileAt;
use super::resolutions::Choice;
use super::tree::TreeEntry;

/// Where a conflict comes from (module docs).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConflictOrigin {
    /// Held in the draft: open, to resolve before it publishes, or resolved there.
    Draft,
    /// Raised by the waiting deploy against live, and not held in the draft.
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
    /// How the draft resolved it; `None` while it is open (or the deploy's).
    pub resolved: Option<Choice>,
}

impl StoredThemes {
    /// Every conflicted path of `theme_id`, in path order, with the bytes of its base, ours
    /// and theirs (module docs). Empty when nothing conflicts.
    pub async fn conflict_sides(&self, theme_id: &str) -> Result<Vec<ConflictSides>> {
        let mut found: Vec<(ConflictOrigin, FileConflict, Option<Choice>)> = Vec::new();
        if let Some(draft) = self.draft(theme_id).await? {
            let open = draft.conflict_list()?;
            let resolved: Vec<(FileConflict, Choice)> = draft
                .resolutions
                .iter()
                .filter(|r| !open.iter().any(|c| c.path == r.path))
                .filter_map(|r| Some((r.conflict.clone()?, r.choice)))
                .collect();
            found.extend(open.into_iter().map(|c| (ConflictOrigin::Draft, c, None)));
            found.extend(
                resolved
                    .into_iter()
                    .map(|(c, choice)| (ConflictOrigin::Draft, c, Some(choice))),
            );
        }
        let held: BTreeSet<String> = found.iter().map(|(_, c, _)| c.path.clone()).collect();
        if let Some(pending) = self.pending_rebase(theme_id).await? {
            found.extend(
                pending
                    .conflicts()
                    .iter()
                    .filter(|c| !held.contains(&c.path))
                    .map(|c| (ConflictOrigin::Deploy, c.clone(), None)),
            );
        }
        found.sort_by(|a, b| a.1.path.cmp(&b.1.path));
        let mut out = Vec::with_capacity(found.len());
        for (origin, conflict, resolved) in found {
            let base = self.side(&conflict.path, conflict.base.as_ref()).await?;
            let ours = self.side(&conflict.path, conflict.ours.as_ref()).await?;
            let theirs = self.side(&conflict.path, conflict.theirs.as_ref()).await?;
            out.push(ConflictSides {
                base,
                ours,
                theirs,
                path: conflict.path,
                origin,
                resolved,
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
