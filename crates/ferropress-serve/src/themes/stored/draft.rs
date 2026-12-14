//! The one draft per theme (`docs/design/theme-editing.md`, section 4.1): every write names
//! the `draft_version` it was based on, and a stale one is refused with `conflict`, so two
//! editors never overwrite each other silently.

use std::collections::{BTreeMap, BTreeSet};

use ferropress_core::theme_audit::{self, ChangeTarget, ThemeAction, ThemeChange};
use ferropress_core::theme_editor::ThemeEditor;
use ferropress_core::txn::{Guard, GuardValue};
use ferropress_core::value::ObjectId;

use super::blobs::{Staged, ref_deltas_of, stage_refs, write_missing};
use super::commit::{Attempt, Outcome, Plan, Role, commit, retrying};
use super::error::{Result, StoredThemeError};
use super::limits::{check_path, check_tree, check_write_count, check_written_file};
use super::markers::check_markers;
use super::records::{DRAFT_TYPE, Draft, ThemeState};
use super::tree::{Tree, TreeEntry, sha256_hex};
use super::{StoredThemes, now_ms};

/// One change a write makes to the draft.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileChange {
    /// Create or replace `path` with `content`: UTF-8 text, or an image's or a font's bytes.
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
    /// Write and delete files in the theme's draft, as `editor`.
    ///
    /// `draft_version` 0 starts a draft, from the live revision's tree (never from this
    /// instance's own folder, which may be an older image mid-deploy); it is refused with
    /// `conflict` if a draft already exists. Any other `draft_version` must be the draft's
    /// current one, or the write is refused with `conflict`. Returns the draft as written,
    /// with its new version.
    ///
    /// Every file is checked against the limits (section 4.5, the gate's
    /// [`check_file`](crate::themes::gate::check_file)) before anything is written, and the
    /// write is refused with every file's problems listed. A write that settles a conflict
    /// the draft holds is refused while it still holds that conflict's markers
    /// ([`super::markers`]), each marker line listed.
    /// The write's `ThemeChange` audit rows (one for the files written, one for those
    /// deleted) commit with it. The bytes are stored after the draft's commit (section
    /// 11.8). If storing them fails, the draft has already moved to its new version: re-read
    /// it and write the same files again, which stores any bytes still missing.
    pub async fn write_files(
        &self,
        editor: &ThemeEditor,
        theme_id: &str,
        draft_version: u64,
        changes: &[FileChange],
    ) -> Result<Draft> {
        check_write_count(changes.len())?;
        let mut seen = BTreeSet::new();
        let mut bytes = BTreeMap::new();
        let mut problems = Vec::new();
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
                    problems.extend(check_written_file(path, content));
                    bytes.insert(sha256_hex(content), content.clone());
                }
                FileChange::Delete { .. } => check_path(path)?,
            }
        }
        if !problems.is_empty() {
            let mut paths: Vec<&str> = problems.iter().filter_map(|p| p.path.as_deref()).collect();
            // Each file's issues come out together, and no path is written twice (refused
            // above), so removing neighbouring repeats leaves each path once.
            paths.dedup();
            return Err(StoredThemeError::InvalidInput {
                message: format!("{} cannot be stored as written", paths.join(", ")),
                field: (paths.len() == 1).then(|| paths[0].to_owned()),
                problems,
            });
        }
        let texts = self.conflict_texts(theme_id, changes).await?;
        let edit = |_: &ThemeState, draft: &mut Draft| {
            check_markers(theme_id, draft, changes, &texts)?;
            apply(&mut draft.tree, changes)?;
            // Writing or deleting a conflicted file resolves it with the content written
            // (section 3.4, step 4: "keep ours, take theirs, or edit"), and writing a
            // resolved one changes its resolution.
            draft.settle_written(seen.iter().copied())?;
            Ok(audit_changes(changes))
        };
        self.edit_draft(
            editor,
            theme_id,
            draft_version,
            "write the draft",
            &bytes,
            edit,
        )
        .await
    }

    /// Change the theme's draft as `editor`, in one transaction guarded on its version:
    /// the shared core of every draft write ([`write_files`](Self::write_files), a reset,
    /// a revert brought into the draft).
    ///
    /// `edit` changes the draft as read (its tree, and any other field it owns) and returns
    /// the `ThemeChange` rows (action and paths) the change records; it may run more than
    /// once, on a fresh read each time, and refuses by returning an error.
    /// `draft_version` 0 starts a draft from the live revision, `edit` being tried on it
    /// first so a change that cannot apply opens no row; any other version must be the
    /// draft's current one. `bytes` holds, by SHA-256, the new blobs it brings, stored after the commit.
    ///
    /// The edited tree is held to the per-theme limits ([`check_tree`]) here, for every
    /// caller, so no write, reset or revert can leave a draft that would not read back.
    pub(super) async fn edit_draft<F>(
        &self,
        editor: &ThemeEditor,
        theme_id: &str,
        draft_version: u64,
        what: &str,
        bytes: &BTreeMap<String, Vec<u8>>,
        edit: F,
    ) -> Result<Draft>
    where
        F: Fn(&ThemeState, &mut Draft) -> Result<Vec<(ThemeAction, Vec<String>)>>,
    {
        let actor = editor.actor();
        let edit = &edit;
        let draft = retrying(what, move || async move {
            let state = self.writable_state(theme_id).await?;
            let row = self.draft_row(theme_id).await?;
            let mut next = match (draft_version, row) {
                (0, None) => {
                    // Refuse a change that cannot apply before opening a row for it.
                    let mut trial = self.fresh_draft(&state).await?;
                    edit(&state, &mut trial)?;
                    check_tree(&trial.tree)?;
                    return self.open_draft(&state).await;
                }
                (0, Some(d)) if d.version == 0 && d.from_revision != state.live => {
                    return self.reopen_draft(&state, &d).await;
                }
                (0, Some(d)) if d.version == 0 => d,
                (0, Some(d)) => {
                    return Err(StoredThemeError::Conflict(format!(
                        "theme {theme_id} already has a draft (version {}); write to it or \
                         discard it",
                        d.version
                    )));
                }
                (v, None) => return Err(gone(theme_id, v)),
                (v, Some(d)) if d.version == 0 => return Err(gone(theme_id, v)),
                (v, Some(d)) if d.version != v => {
                    return Err(stale(theme_id, v, d.version));
                }
                (_, Some(d)) => d,
            };
            let old = next.clone();
            let old_from_revision = next.from_revision;
            let audit = edit(&state, &mut next)?;
            let old_version = next.version;
            next.version += 1;
            let mut plan = Plan::new();
            // Guarded on the tree's origin too: bringing an opened row up to date keeps it at
            // version 0 but changes `from_revision` (and the tree the deltas below are from).
            stage_draft(
                &mut plan,
                &next,
                Guard::field_eq("version", GuardValue::U64(old_version))
                    .and_eq("from_revision", GuardValue::U64(old_from_revision)),
            )?;
            let at = now_ms();
            plan.audit(|tx| {
                for (action, paths) in &audit {
                    let change = ThemeChange {
                        theme_id: theme_id.to_owned(),
                        action: *action,
                        paths: paths.clone(),
                        target: ChangeTarget::Draft(next.id),
                    };
                    theme_audit::stage(tx, actor, &change, at);
                }
            });
            let deltas = ref_deltas_of(old.blobs(), next.blobs());
            if let Staged::Deleting(sha) =
                stage_refs(self.store.as_ref(), &mut plan, &deltas).await?
            {
                return Ok(Attempt::WaitForSweep(sha));
            }
            Ok(match commit(self.store.as_ref(), plan).await? {
                Outcome::Committed(_) => Attempt::Done(next),
                Outcome::RetryObjects => Attempt::Retry,
                // The opened row was brought up to date under us; re-read it and write again
                // (a write that landed meanwhile makes the re-read a conflict).
                Outcome::Lost(Role::Draft) if old_version == 0 => Attempt::Retry,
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

    /// The draft a first write starts: version 0, on the live revision's tree and base.
    async fn fresh_draft(&self, state: &ThemeState) -> Result<Draft> {
        let live = self.revision(&state.theme_id, state.live).await?;
        Ok(Draft {
            id: ObjectId(0),
            theme_id: state.theme_id.clone(),
            version: 0,
            from_revision: live.number,
            from_base: live.base_hash,
            chosen_base: String::new(),
            newest_at_choice: String::new(),
            revert: None,
            tree: live.tree,
            conflicts: None,
            resolutions: Vec::new(),
        })
    }

    /// Open the theme's draft row, at version 0 with the live tree, in a transaction of
    /// its own (see [`Draft`]): the first write then names the row in its audit record.
    /// Whoever opens it, the caller re-reads and writes to it.
    pub(super) async fn open_draft(&self, state: &ThemeState) -> Result<Attempt<Draft>> {
        let opened = self.fresh_draft(state).await?;
        check_tree(&opened.tree)?;
        let mut plan = Plan::new();
        plan.create(Role::Draft, DRAFT_TYPE, opened.fields());
        let deltas = ref_deltas_of(BTreeSet::new(), opened.blobs());
        if let Staged::Deleting(sha) = stage_refs(self.store.as_ref(), &mut plan, &deltas).await? {
            return Ok(Attempt::WaitForSweep(sha));
        }
        match commit(self.store.as_ref(), plan).await? {
            // Opened here, or by a racing writer (the unique `theme_id`): either way, re-read.
            Outcome::Committed(_) | Outcome::RetryObjects | Outcome::Lost(_) => Ok(Attempt::Retry),
        }
    }

    /// Bring an opened (version 0) draft row that live has moved past up to date: it was
    /// left by a first write that never landed, and a draft starts from the live revision.
    async fn reopen_draft(&self, state: &ThemeState, opened: &Draft) -> Result<Attempt<Draft>> {
        let live = self.revision(&state.theme_id, state.live).await?;
        let mut fresh = opened.clone();
        fresh.from_revision = live.number;
        fresh.from_base = live.base_hash;
        fresh.tree = live.tree;
        let mut plan = Plan::new();
        stage_draft(
            &mut plan,
            &fresh,
            Guard::field_eq("version", GuardValue::U64(0))
                .and_eq("from_revision", GuardValue::U64(opened.from_revision)),
        )?;
        let deltas = ref_deltas_of(opened.blobs(), fresh.blobs());
        if let Staged::Deleting(sha) = stage_refs(self.store.as_ref(), &mut plan, &deltas).await? {
            return Ok(Attempt::WaitForSweep(sha));
        }
        match commit(self.store.as_ref(), plan).await? {
            Outcome::Committed(_) | Outcome::RetryObjects | Outcome::Lost(_) => Ok(Attempt::Retry),
        }
    }

    /// Discard the theme's draft, as `editor`, if it is still at `draft_version`. Its blobs
    /// lose the draft's references (the sweep collects any that nothing else names), and
    /// the discard's audit row commits with it.
    pub async fn discard_draft(
        &self,
        editor: &ThemeEditor,
        theme_id: &str,
        draft_version: u64,
    ) -> Result<()> {
        let actor = editor.actor();
        retrying("discard the draft", move || async move {
            let draft = self
                .draft(theme_id)
                .await?
                .ok_or_else(|| gone(theme_id, draft_version))?;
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
            plan.audit(|tx| {
                let change = ThemeChange {
                    theme_id: theme_id.to_owned(),
                    action: ThemeAction::Discard,
                    paths: Vec::new(),
                    target: ChangeTarget::Draft(draft.id),
                };
                theme_audit::stage(tx, actor, &change, now_ms());
            });
            let deltas = ref_deltas_of(draft.blobs(), BTreeSet::new());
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

/// Stage `draft` as its row's new fields in `plan`, guarded by `guard`, once its tree is
/// within the per-theme limits ([`check_tree`]); refused with `invalid_input` otherwise.
///
/// The one way a draft row is updated: an edit ([`StoredThemes::edit_draft`]), a rebase
/// and a conflict resolution (`super::draft_rebase`), and bringing an opened row up to date
/// all stage it here, and opening a row checks its tree the same way. So however a draft's
/// tree was made (written, reset, merged by a rebase or a revert, or a side taken at a
/// conflict), the stored draft reads back: `ThemeFiles::new` never refuses it as corrupt.
pub(super) fn stage_draft(plan: &mut Plan, draft: &Draft, guard: Guard) -> Result<()> {
    check_tree(&draft.tree)?;
    plan.update_if(Role::Draft, DRAFT_TYPE, draft.id, draft.fields(), guard);
    Ok(())
}

/// The audit rows a write records: one `write` naming the paths written, one `delete`
/// naming those deleted, each only if there are any.
fn audit_changes(changes: &[FileChange]) -> Vec<(ThemeAction, Vec<String>)> {
    let mut written = Vec::new();
    let mut deleted = Vec::new();
    for change in changes {
        match change {
            FileChange::Write { path, .. } => written.push(path.clone()),
            FileChange::Delete { path } => deleted.push(path.clone()),
        }
    }
    [
        (ThemeAction::Write, written),
        (ThemeAction::Delete, deleted),
    ]
    .into_iter()
    .filter(|(_, paths)| !paths.is_empty())
    .collect()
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

/// The `conflict` for a write to a draft that no longer exists.
pub(super) fn gone(theme_id: &str, given: u64) -> StoredThemeError {
    StoredThemeError::Conflict(format!(
        "theme {theme_id} has no draft (version {given} was published or discarded)"
    ))
}

/// The `conflict` for a write based on a stale draft version.
pub(super) fn stale(theme_id: &str, given: u64, current: u64) -> StoredThemeError {
    StoredThemeError::Conflict(format!(
        "the draft of {theme_id} is at version {current}, not {given}: someone else wrote to \
         it; re-read it and apply your change again"
    ))
}
