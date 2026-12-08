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
//! - **The pending deploy's conflicts** the draft does not hold (not brought in yet). With
//!   no draft they are the deploy's against live, ours being live's version. With a draft,
//!   and a deploy newer than its choices ([`deploy_is_newer`]: it arrived after the draft
//!   settled on its base), they are what bringing the deploy into the draft would ask
//!   ([`StoredThemes::deploy_questions`]), ours being the draft's version: so a deploy that
//!   changes a file only the draft edited is a conflict before the rebase, as after it. A
//!   choice the draft made before this deploy arrived is listed as made only while that
//!   rebase would leave it standing (the deploy left the file alone, or asks the very
//!   question the draft answered); otherwise the deploy's question is listed in its place.
//!   A draft on a base a person chose while this deploy was already waiting publishes onto
//!   that base and drops the deploy, so its choices stand and are listed.
//!
//! A choice the newer deploy's conflict hides can't be changed in the draft
//! ([`StoredThemes::resolve_conflicts`](super::StoredThemes::resolve_conflicts) refuses it):
//! its kept sides are not the ones listed, so choosing between them would apply a side the
//! person never saw. Bringing the deploy into the draft asks it again with both.
//!
//! For a text file both sides have, each comes with a proposed resolution: the line-level
//! three-way merge of ours and theirs from the base bytes (`super::line_merge`), clean or
//! holding conflict markers. A binary file is never merged, and neither is a file one side
//! deleted (that question is the whole file, kept or gone).

use std::collections::BTreeSet;

use super::StoredThemes;
use super::blobs::read_entry;
use super::error::Result;
use super::line_merge::{LineMerge, merge_lines};
use super::merge::FileConflict;
use super::read::FileAt;
use super::rebase::PendingRebase;
use super::records::Draft;
use super::resolutions::Choice;
use super::tree::TreeEntry;
use crate::themes::gate::is_binary_asset;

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
    /// The proposed line merge of ours and theirs (module docs); `None` for a binary file
    /// or one a side lacks.
    pub merged: Option<LineMerge>,
}

impl StoredThemes {
    /// Every conflicted path of `theme_id`, in path order, with the bytes of its base, ours
    /// and theirs (module docs). Empty when nothing conflicts.
    pub async fn conflict_sides(&self, theme_id: &str) -> Result<Vec<ConflictSides>> {
        let mut found: Vec<(ConflictOrigin, FileConflict, Option<Choice>)> = Vec::new();
        let pending = self.pending_rebase(theme_id).await?;
        // The deploy's questions: against live with no draft, else what bringing it into the
        // draft would ask (none when the draft settled on it or passed it over).
        let mut asked: Vec<FileConflict> = match &pending {
            Some(p) => p.conflicts().to_vec(),
            None => Vec::new(),
        };
        if let Some(draft) = self.draft(theme_id).await? {
            let open = draft.conflict_list()?;
            let newer = self.deploy_questions(&draft, pending.as_ref()).await?;
            let resolved: Vec<(FileConflict, Choice)> = draft
                .resolutions
                .iter()
                .filter(|r| !open.iter().any(|c| c.path == r.path))
                .filter(|r| newer.iter().all(|c| c.path != r.path))
                .filter_map(|r| Some((r.conflict.clone()?, r.choice)))
                .collect();
            found.extend(open.into_iter().map(|c| (ConflictOrigin::Draft, c, None)));
            found.extend(
                resolved
                    .into_iter()
                    .map(|(c, choice)| (ConflictOrigin::Draft, c, Some(choice))),
            );
            if deploy_is_newer(&draft, pending.as_ref()) {
                asked = newer;
            }
        }
        let held: BTreeSet<String> = found.iter().map(|(_, c, _)| c.path.clone()).collect();
        found.extend(
            asked
                .into_iter()
                .filter(|c| !held.contains(&c.path))
                .map(|c| (ConflictOrigin::Deploy, c, None)),
        );
        found.sort_by(|a, b| a.1.path.cmp(&b.1.path));
        let mut out = Vec::with_capacity(found.len());
        for (origin, conflict, resolved) in found {
            let base = self.side(&conflict.path, conflict.base.as_ref()).await?;
            let ours = self.side(&conflict.path, conflict.ours.as_ref()).await?;
            let theirs = self.side(&conflict.path, conflict.theirs.as_ref()).await?;
            out.push(ConflictSides {
                merged: proposal(
                    &conflict.path,
                    base.as_ref(),
                    ours.as_ref(),
                    theirs.as_ref(),
                ),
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

/// Whether the `pending` deploy arrived after `draft` settled on its base, so is newer than
/// any choice it made (module docs): it is not the base the draft was rebased onto by default
/// (`from_base`), or, for a draft on a base a person chose, not the newest base when they
/// chose (`newest_at_choice`: a deploy waiting then was passed over, and publishing onto the
/// chosen base drops it).
pub(super) fn deploy_is_newer(draft: &Draft, pending: Option<&PendingRebase>) -> bool {
    let settled_against = if draft.chosen_base.is_empty() {
        &draft.from_base
    } else {
        &draft.newest_at_choice
    };
    pending.is_some_and(|p| &p.onto != settled_against)
}

/// The line merge of a conflict's sides, for a text file both sides have (module docs): not
/// an image or a font, and every side present valid UTF-8. An absent base (both sides added
/// the file) merges from the empty text.
fn proposal(
    path: &str,
    base: Option<&FileAt>,
    ours: Option<&FileAt>,
    theirs: Option<&FileAt>,
) -> Option<LineMerge> {
    if is_binary_asset(path) {
        return None;
    }
    let text = |f: &FileAt| std::str::from_utf8(&f.bytes).ok().map(str::to_owned);
    let base = match base {
        Some(f) => text(f)?,
        None => String::new(),
    };
    Some(merge_lines(&base, &text(ours?)?, &text(theirs?)?))
}
