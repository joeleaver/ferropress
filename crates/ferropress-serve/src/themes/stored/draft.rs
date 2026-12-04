//! The one draft per theme (`docs/design/theme-editing.md`, section 4.1): every write names
//! the `draft_version` it was based on, and a stale one is refused with `conflict`, so two
//! editors never overwrite each other silently.

use std::collections::{BTreeMap, BTreeSet};

use ferropress_core::txn::{Guard, GuardValue};

use super::StoredThemes;
use super::blobs::{Staged, ref_deltas, stage_refs, write_missing};
use super::commit::{Attempt, Outcome, Plan, Role, commit, retrying};
use super::error::{Result, StoredThemeError};
use super::limits::{check_path, check_text_file, check_tree, check_write_count};
use super::records::{DRAFT_TYPE, Draft};
use super::tree::{Tree, TreeEntry, sha256_hex};

/// One change a write makes to the draft.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileChange {
    /// Create or replace `path` with `content` (UTF-8 text in P1).
    Write { path: String, content: Vec<u8> },
    /// Remove `path` from the draft.
    Delete { path: String },
}

impl FileChange {
    fn path(&self) -> &str {
        match self {
            Self::Write { path, .. } | Self::Delete { path } => path,
        }
    }
}

impl StoredThemes {
    /// Write and delete files in the theme's draft.
    ///
    /// `draft_version` 0 starts a draft, from the live revision's tree (never from this
    /// instance's own folder, which may be an older image mid-deploy); it is refused with
    /// `conflict` if a draft already exists. Any other `draft_version` must be the draft's
    /// current one, or the write is refused with `conflict`. Returns the draft as written,
    /// with its new version.
    ///
    /// Every file is checked against the limits (section 4.5) before anything is written.
    /// The bytes are stored after the draft's commit (section 11.8). If storing them fails,
    /// the draft has already moved to its new version: re-read it and write the same files
    /// again, which stores any bytes still missing.
    pub async fn write_files(
        &self,
        theme_id: &str,
        draft_version: u64,
        changes: &[FileChange],
    ) -> Result<Draft> {
        check_write_count(changes.len())?;
        let mut seen = BTreeSet::new();
        let mut bytes = BTreeMap::new();
        for change in changes {
            let path = change.path();
            if !seen.insert(path) {
                return Err(StoredThemeError::invalid_path(
                    path,
                    format!("{path} is changed twice in one write"),
                ));
            }
            match change {
                FileChange::Write { content, .. } => {
                    check_text_file(path, content)?;
                    bytes.insert(sha256_hex(content), content.clone());
                }
                FileChange::Delete { .. } => check_path(path)?,
            }
        }
        let bytes = &bytes;
        let draft = retrying("write the draft", move || async move {
            let state = self.writable_state(theme_id).await?;
            let current = self.draft(theme_id).await?;
            let (old_tree, mut next) = match (draft_version, current) {
                (0, None) => {
                    let live = self.revision(theme_id, state.live).await?;
                    let draft = Draft {
                        id: ferropress_core::value::ObjectId(0),
                        theme_id: theme_id.to_owned(),
                        version: 0,
                        from_revision: live.number,
                        from_base: live.base_hash,
                        chosen_base: String::new(),
                        newest_at_choice: String::new(),
                        revert: None,
                        tree: live.tree,
                        conflicts: None,
                    };
                    (None, draft)
                }
                (0, Some(d)) => {
                    return Err(StoredThemeError::Conflict(format!(
                        "theme {theme_id} already has a draft (version {}); write to it or \
                         discard it",
                        d.version
                    )));
                }
                (v, None) => {
                    return Err(StoredThemeError::Conflict(format!(
                        "theme {theme_id} has no draft any more (version {v} was published or \
                         discarded)"
                    )));
                }
                (v, Some(d)) if d.version != v => {
                    return Err(stale(theme_id, v, d.version));
                }
                (_, Some(d)) => (Some(d.tree.clone()), d),
            };
            apply(&mut next.tree, changes)?;
            check_tree(&next.tree)?;
            let old_version = next.version;
            next.version += 1;
            let mut plan = Plan::new();
            let draft_op = plan.next_op();
            match old_tree {
                None => plan.create(Role::Draft, DRAFT_TYPE, next.fields()),
                Some(_) => plan.update_if(
                    Role::Draft,
                    DRAFT_TYPE,
                    next.id,
                    next.fields(),
                    Guard::field_eq("version", GuardValue::U64(old_version)),
                ),
            }
            let deltas = ref_deltas(old_tree.as_ref(), Some(&next.tree));
            if let Staged::Deleting(sha) =
                stage_refs(self.store.as_ref(), &mut plan, &deltas).await?
            {
                return Ok(Attempt::WaitForSweep(sha));
            }
            Ok(match commit(self.store.as_ref(), plan).await? {
                Outcome::Committed(done) => {
                    if old_tree.is_none() {
                        next.id = done.created_by(draft_op);
                    }
                    Attempt::Done(next)
                }
                Outcome::RetryObjects => Attempt::Retry,
                Outcome::Lost(_) if draft_version == 0 => {
                    return Err(StoredThemeError::Conflict(format!(
                        "another writer started a draft of {theme_id} first"
                    )));
                }
                Outcome::Lost(_) => return Err(moved(theme_id, draft_version)),
            })
        })
        .await?;
        write_missing(self.blobs.as_ref(), &draft.tree.blobs(), bytes).await?;
        Ok(draft)
    }

    /// Discard the theme's draft, if it is still at `draft_version`. Its blobs lose the
    /// draft's references; the sweep collects any that nothing else names.
    pub async fn discard_draft(&self, theme_id: &str, draft_version: u64) -> Result<()> {
        retrying("discard the draft", move || async move {
            let draft = self.draft(theme_id).await?.ok_or_else(|| {
                StoredThemeError::Conflict(format!(
                    "theme {theme_id} has no draft (version {draft_version} was published or \
                     discarded)"
                ))
            })?;
            if draft.version != draft_version {
                return Err(stale(theme_id, draft_version, draft.version));
            }
            let mut plan = Plan::new();
            plan.delete_if(
                Role::Draft,
                DRAFT_TYPE,
                draft.id,
                Guard::field_eq("version", GuardValue::U64(draft.version)),
            );
            let deltas = ref_deltas(Some(&draft.tree), None);
            if let Staged::Deleting(sha) =
                stage_refs(self.store.as_ref(), &mut plan, &deltas).await?
            {
                return Ok(Attempt::WaitForSweep(sha));
            }
            Ok(match commit(self.store.as_ref(), plan).await? {
                Outcome::Committed(_) => Attempt::Done(()),
                Outcome::RetryObjects => Attempt::Retry,
                Outcome::Lost(_) => return Err(moved(theme_id, draft_version)),
            })
        })
        .await
    }
}

/// Apply `changes` to `tree`. Deleting a path the tree lacks is refused.
fn apply(tree: &mut Tree, changes: &[FileChange]) -> Result<()> {
    for change in changes {
        match change {
            FileChange::Write { path, content } => {
                tree.insert(path.clone(), TreeEntry::of(content));
            }
            FileChange::Delete { path } => {
                if tree.remove(path).is_none() {
                    return Err(StoredThemeError::invalid_path(
                        path,
                        format!("{path} is not in the draft"),
                    ));
                }
            }
        }
    }
    Ok(())
}

/// The `conflict` for a write whose draft another writer changed while it committed.
pub(super) fn moved(theme_id: &str, given: u64) -> StoredThemeError {
    StoredThemeError::Conflict(format!(
        "the draft of {theme_id} changed after version {given}: someone else wrote to it; \
         re-read it and apply your change again"
    ))
}

/// The `conflict` for a write based on a stale draft version.
pub(super) fn stale(theme_id: &str, given: u64, current: u64) -> StoredThemeError {
    StoredThemeError::Conflict(format!(
        "the draft of {theme_id} is at version {current}, not {given}: someone else wrote to \
         it; re-read it and apply your change again"
    ))
}
