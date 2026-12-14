//! Bringing the draft up to date (`rebase_theme`; `docs/design/theme-editing.md`, sections
//! 3.4 step 4 and 5, and 4.1), and resolving its conflicts per file.
//!
//! The draft is rebased onto an **upstream** tree:
//!
//! - by default, the live revision, rebased onto the pending deploy's files when a rebase
//!   is pending (step 4), so publishing the draft lands on the newest base and clears it;
//! - with a chosen base (step 5), the live revision rebased onto this instance's own files,
//!   which become the newest base only when the draft is published (the draft records
//!   `chosen_base` and `newest_at_choice`, and publish is guarded on the latter). Nothing
//!   shared changes before then.
//!
//! With no draft, the draft becomes the upstream tree. With one, the draft's own changes
//! (from the tree it sits on, the live revision it started from rebased onto its publish
//! base, to now) are merged onto the upstream tree with the same file-level rule. A
//! conflict still held open stands against the newest version of its theirs until a person
//! resolves it (`merge_draft`). Any new conflicts join the list. A conflicted file holds our
//! version until it is resolved: kept, replaced by theirs ([`StoredThemes::resolve_conflicts`]),
//! or written ([`StoredThemes::write_files`]).

use std::collections::{BTreeMap, BTreeSet};

use ferropress_core::theme_audit::{self, ChangeTarget, ThemeAction, ThemeChange};
use ferropress_core::theme_editor::ThemeEditor;
use ferropress_core::txn::{Guard, GuardValue};

use super::blobs::{Staged, ref_deltas_of, stage_refs};
use super::commit::{Attempt, Outcome, Plan, commit, retrying};
use super::conflict_sides::deploy_is_newer;
use super::draft::{gone, moved, stage_draft, stale};
use super::error::{Result, StoredThemeError};
use super::limits::refuse_past_limits;
use super::merge::{
    ConflictSource, FileConflict, conflicts_from_json, conflicts_to_json, same, three_way,
};
use super::rebase::{PendingRebase, pending_of};
use super::records::{Draft, ThemeState};
use super::resolutions::{ConflictResolution, Resolution};
use super::status::LocalThemes;
use super::tree::Tree;
use super::{StoredThemes, now_ms};

/// What to rebase the draft onto.
#[derive(Debug, Clone, Copy)]
pub enum RebaseTarget<'a> {
    /// The live revision, and the pending deploy's files if a rebase is pending.
    Live,
    /// This instance's own files (section 3.4, step 5): `seen_base` is the base hash the
    /// person saw, and `local` this instance's folders. Refused with `conflict` if this
    /// instance's files for the theme are not `seen_base` (the request reached another
    /// instance).
    Files {
        seen_base: &'a str,
        local: &'a LocalThemes,
    },
}

/// The draft after a rebase, and what the rebase did to it (the surface's `rebase_theme`
/// result).
#[derive(Debug, Clone, PartialEq)]
pub struct DraftRebased {
    pub draft: Draft,
    /// The files whose version the rebase changed in the draft, in path order.
    pub merged: Vec<String>,
    /// The files still to resolve.
    pub conflicts: Vec<FileConflict>,
    /// The files the rebase took back to a version an earlier base had, for the person to
    /// check (section 3.4, step 3).
    pub older_versions: Vec<String>,
}

/// The upstream tree, its base, and what rebasing onto it found.
struct Upstream {
    tree: Tree,
    base: String,
    chosen: bool,
    conflicts: Vec<FileConflict>,
    older_versions: Vec<String>,
}

impl StoredThemes {
    /// Bring the theme's draft up to date (module docs), as `editor`, starting one if there
    /// is none. A draft already on the upstream (started from the live revision, on its
    /// base) is returned unchanged.
    ///
    /// **A rebase past the theme's limits is refused** with `invalid_input`, listing every
    /// limit it breaks, and the draft is left as it was: the draft adds 20 page templates, a
    /// deploy adds 20 others, and together they are more than a theme may declare. That is
    /// not a conflict: no file's two versions disagree, so there is no side to keep or take
    /// that the conflict list could offer, and no per-file question would settle it. Nor is
    /// the draft kept unrebased and reported in a successful result: that leaves the draft
    /// exactly as a refusal does, still unable to publish until it is rebased, while
    /// looking like the rebase happened. So it is refused like the rebase's other refusals:
    /// the person deletes files from the draft (a write may, while the draft sits on its
    /// old base) and rebases again.
    pub async fn rebase_draft(
        &self,
        editor: &ThemeEditor,
        theme_id: &str,
        target: RebaseTarget<'_>,
    ) -> Result<DraftRebased> {
        let actor = editor.actor();
        retrying("rebase the draft", move || async move {
            let state = self.writable_state(theme_id).await?;
            let upstream = self.upstream(&state, target).await?;
            let row = self.draft_row(theme_id).await?;
            let Some(row) = row else {
                return self.open_draft(&state).await.map(|a| match a {
                    Attempt::WaitForSweep(sha) => Attempt::WaitForSweep(sha),
                    _ => Attempt::Retry,
                });
            };
            let written = row.version > 0;
            if written && row.from_revision == state.live && row.publish_base() == upstream.base {
                return Ok(Attempt::Done(DraftRebased {
                    conflicts: conflicts_from_json(row.conflicts.as_ref())?,
                    draft: row,
                    merged: Vec::new(),
                    older_versions: upstream.older_versions,
                }));
            }
            let (tree, conflicts) = self.rebased(theme_id, &row, &upstream).await?;
            refuse_past_limits(
                &tree,
                &format!(
                    "rebasing the draft of {theme_id} would exceed the theme's limits: the \
                     draft's files merged with the newer version are too many; delete files \
                     in the draft (its own, or ones it shares with the theme) and rebase again"
                ),
            )?;
            let older_versions: Vec<String> = upstream
                .older_versions
                .iter()
                .filter(|p| tree.get(p) == upstream.tree.get(p))
                .cloned()
                .collect();
            let merged: Vec<String> = changed_paths(&row.tree, &tree)
                .into_iter()
                .filter(|p| !conflicts.iter().any(|c| &c.path == p))
                .collect();
            let mut next = row.clone();
            next.version = row.version + 1;
            next.from_revision = state.live;
            next.from_base = upstream.base.clone();
            next.chosen_base = if upstream.chosen {
                upstream.base.clone()
            } else {
                String::new()
            };
            next.newest_at_choice = if upstream.chosen {
                state.newest_base.clone()
            } else {
                String::new()
            };
            // A choice the rebase changed the file under, or whose file conflicts again, is
            // no longer the draft's.
            next.resolutions
                .retain(|r| r.holds_in(&tree) && !conflicts.iter().any(|c| c.path == r.path));
            next.tree = tree;
            next.conflicts = conflicts_to_json(&conflicts);
            let mut plan = Plan::new();
            stage_draft(
                &mut plan,
                &next,
                Guard::field_eq("version", GuardValue::U64(row.version))
                    .and_eq("from_revision", GuardValue::U64(row.from_revision)),
            )?;
            let mut paths: BTreeSet<String> = merged.iter().cloned().collect();
            paths.extend(conflicts.iter().map(|c| c.path.clone()));
            plan.audit(|tx| {
                let change = ThemeChange {
                    theme_id: theme_id.to_owned(),
                    action: ThemeAction::Rebase,
                    paths: paths.into_iter().collect(),
                    target: ChangeTarget::Draft(row.id),
                };
                theme_audit::stage(tx, actor, &change, now_ms());
            });
            let deltas = ref_deltas_of(row.blobs(), next.blobs());
            if let Staged::Deleting(sha) =
                stage_refs(self.store.as_ref(), &mut plan, &deltas).await?
            {
                return Ok(Attempt::WaitForSweep(sha));
            }
            Ok(match commit(self.store.as_ref(), plan).await? {
                Outcome::Committed(_) => Attempt::Done(DraftRebased {
                    draft: next,
                    merged,
                    conflicts,
                    older_versions,
                }),
                Outcome::RetryObjects => Attempt::Retry,
                // The draft or the state moved under us: an opened row being taken over, or
                // a write; re-read and rebase again (a write is merged like any other).
                Outcome::Lost(_) => Attempt::Retry,
            })
        })
        .await
    }

    /// Resolve conflicted files of the draft at `draft_version`, as `editor`: each path
    /// keeps our version or takes theirs, and leaves the conflict list. The draft records
    /// each choice ([`ConflictResolution`]) with the conflict's sides, and publishing it
    /// records the choices in the revision, so a later deploy that takes a chosen file back
    /// to an older version waits for a person. A path resolved already (by a choice or a
    /// write) is resolved again from the sides the draft kept, so a choice can be changed
    /// back exactly until the draft publishes, unless a newer deploy changed the file again
    /// since (its conflict is listed in place of the choice, `super::conflict_sides`): that
    /// path is refused with `invalid_input` until the draft is rebased onto the deploy. A
    /// path that is neither is refused with `invalid_input`; a stale version with `conflict`.
    pub async fn resolve_conflicts(
        &self,
        editor: &ThemeEditor,
        theme_id: &str,
        draft_version: u64,
        resolutions: &[(String, Resolution)],
    ) -> Result<Draft> {
        let actor = editor.actor();
        retrying("resolve the draft's conflicts", move || async move {
            let draft = self
                .draft(theme_id)
                .await?
                .ok_or_else(|| gone(theme_id, draft_version))?;
            if draft.version != draft_version {
                return Err(stale(theme_id, draft_version, draft.version));
            }
            let mut conflicts = conflicts_from_json(draft.conflicts.as_ref())?;
            let mut next = draft.clone();
            let mut paths = Vec::new();
            let mut newer = None;
            for (path, resolution) in resolutions {
                let conflict = match conflicts.iter().position(|c| &c.path == path) {
                    Some(at) => conflicts.remove(at),
                    // Resolved already: choose again from the sides the draft kept, unless a
                    // newer deploy asks another question there (`super::conflict_sides`).
                    None => {
                        let kept = next.resolved_conflict(path).cloned().ok_or_else(|| {
                            StoredThemeError::invalid_path(
                                path,
                                format!("{path} is not a conflict in the draft of {theme_id}"),
                            )
                        })?;
                        if newer.is_none() {
                            let pending = self.pending_rebase(theme_id).await?;
                            newer = Some(self.deploy_questions(&draft, pending.as_ref()).await?);
                        }
                        if newer.iter().flatten().any(|c| &c.path == path) {
                            return Err(StoredThemeError::invalid_path(
                                path,
                                format!(
                                    "a newer deploy changed {path} again since the draft's \
                                     choice there, so that choice no longer answers its \
                                     conflict; bring the draft up to date (rebase) to resolve \
                                     the deploy's conflict"
                                ),
                            ));
                        }
                        kept
                    }
                };
                let chosen = ConflictResolution::of(&conflict, *resolution, draft.publish_base());
                next.resolutions.retain(|r| &r.path != path);
                next.resolutions.push(chosen);
                let pick = match resolution {
                    Resolution::KeepOurs => conflict.ours,
                    Resolution::TakeTheirs => conflict.theirs,
                };
                match pick {
                    Some(entry) => next.tree.insert(path.clone(), entry),
                    None => {
                        next.tree.remove(path);
                    }
                }
                paths.push(path.clone());
            }
            next.version += 1;
            next.conflicts = conflicts_to_json(&conflicts);
            let mut plan = Plan::new();
            // Taking theirs where the draft deleted a file adds it back, which can take the
            // tree past the limits: staging refuses that (`invalid_input`).
            stage_draft(
                &mut plan,
                &next,
                Guard::field_eq("version", GuardValue::U64(draft.version)),
            )?;
            plan.audit(|tx| {
                let change = ThemeChange {
                    theme_id: theme_id.to_owned(),
                    action: ThemeAction::Resolve,
                    paths: paths.clone(),
                    target: ChangeTarget::Draft(draft.id),
                };
                theme_audit::stage(tx, actor, &change, now_ms());
            });
            let deltas = ref_deltas_of(draft.blobs(), next.blobs());
            if let Staged::Deleting(sha) =
                stage_refs(self.store.as_ref(), &mut plan, &deltas).await?
            {
                return Ok(Attempt::WaitForSweep(sha));
            }
            Ok(match commit(self.store.as_ref(), plan).await? {
                Outcome::Committed(_) => Attempt::Done(next),
                Outcome::RetryObjects => Attempt::Retry,
                Outcome::Lost(_) => return Err(moved(theme_id, draft_version)),
            })
        })
        .await
    }

    /// The draft's tree and conflicts once rebased onto `upstream`: a draft never written
    /// becomes the upstream tree; a written one has its own changes merged onto it
    /// ([`merge_draft`]).
    async fn rebased(
        &self,
        theme_id: &str,
        draft: &Draft,
        upstream: &Upstream,
    ) -> Result<(Tree, Vec<FileConflict>)> {
        if draft.version == 0 {
            return Ok((upstream.tree.clone(), upstream.conflicts.clone()));
        }
        let start = self.draft_start(theme_id, draft).await?;
        let held = conflicts_from_json(draft.conflicts.as_ref())?;
        Ok(merge_draft(&start, draft, &held, upstream))
    }

    /// What bringing the `pending` deploy into `draft` would ask, when the deploy is newer
    /// than the draft's choices ([`deploy_is_newer`]): the conflicts of the very rebase
    /// [`StoredThemes::rebase_draft`] would make onto live and the deploy, each with the
    /// draft's version as ours. So a deploy that changes a file only the draft edited, or one
    /// the draft chose a side of against an older deploy, is a question before the rebase as
    /// it is after it (`super::conflict_sides`). Empty when no newer deploy waits.
    pub(super) async fn deploy_questions(
        &self,
        draft: &Draft,
        pending: Option<&PendingRebase>,
    ) -> Result<Vec<FileConflict>> {
        if !deploy_is_newer(draft, pending) {
            return Ok(Vec::new());
        }
        let theme_id = &draft.theme_id;
        let Some(state) = self.state(theme_id).await? else {
            return Ok(Vec::new());
        };
        let upstream = self.upstream(&state, RebaseTarget::Live).await?;
        Ok(self.rebased(theme_id, draft, &upstream).await?.1)
    }

    /// The tree `draft` sits on, which its own changes are measured from: the revision it
    /// started from, or, after a rebase onto another base, that revision's tree rebased onto
    /// it (the same merge the rebase made; conflicted files keep the revision's version, and
    /// a resolution counts as the draft's change). Recomputed from immutable trees, so it is
    /// the tree the earlier rebase produced.
    async fn draft_start(&self, theme_id: &str, draft: &Draft) -> Result<Tree> {
        let from = self.revision(theme_id, draft.from_revision).await?;
        let on = draft.publish_base();
        if on == from.base_hash {
            return Ok(from.tree);
        }
        let old = self.recorded_base(theme_id, &from.base_hash).await?;
        let onto = self.recorded_base(theme_id, on).await?;
        Ok(three_way(&old.tree, &from.tree, &onto.tree).tree)
    }

    /// The tree a draft is rebased onto (module docs).
    async fn upstream(&self, state: &ThemeState, target: RebaseTarget<'_>) -> Result<Upstream> {
        let theme_id = &state.theme_id;
        let live = self.revision(theme_id, state.live).await?;
        let (onto, chosen) = match target {
            RebaseTarget::Files { seen_base, local } => {
                if local.base_hash(theme_id) != Some(seen_base) {
                    return Err(StoredThemeError::Conflict(format!(
                        "this server's files for {theme_id} are not base {seen_base}; \
                         ask again from the server whose files you chose"
                    )));
                }
                (Some(seen_base.to_owned()), seen_base != state.newest_base)
            }
            RebaseTarget::Live => (pending_of(state)?.map(|(_, onto)| onto), false),
        };
        let onto = match onto {
            Some(hash) if hash != live.base_hash => self.recorded_base(theme_id, &hash).await?,
            _ => {
                return Ok(Upstream {
                    tree: live.tree,
                    base: live.base_hash,
                    chosen,
                    conflicts: Vec::new(),
                    older_versions: Vec::new(),
                });
            }
        };
        let from = self.recorded_base(theme_id, &live.base_hash).await?;
        let merge = three_way(&from.tree, &live.tree, &onto.tree);
        let older_versions = self.older_versions(&merge, &from, &onto).await?;
        Ok(Upstream {
            tree: merge.tree,
            base: onto.tree_hash,
            chosen,
            conflicts: merge.conflicts,
            older_versions,
        })
    }
}

/// Merge the draft's own changes (from `start`, the tree it sits on) onto the upstream tree.
/// The conflicts are the draft's against upstream, then upstream's own (each showing the
/// draft's version as ours), one per path.
///
/// A conflict the draft still `held` open is an open question, not an accepted change, so it
/// stands until a person resolves it:
///
/// - **A rebase's** ([`ConflictSource::Rebase`]): at its path `start` holds that rebase's
///   upstream version (its theirs), which the draft's version (its ours) was never weighed
///   against. So where the draft still holds its ours there and `start` its theirs, the
///   draft's change is measured from the conflict's base instead. The merge then raises it
///   again with this upstream's version as theirs while upstream still differs from both,
///   and drops it, keeping the draft's version, once upstream equals the draft's version or
///   is back to the base. Upstream's own conflicts are found again from this upstream.
/// - **A revert's** ([`ConflictSource::Revert`]): the reverted revision's edit against the
///   newest files, which has nothing to do with `start` (the live revision the revert
///   replaces), so measuring from `start` would drop it whenever upstream leaves the file
///   alone. It keeps its base and the draft's version as ours, against the newest theirs:
///   upstream's own theirs where upstream raises the path too (the newest files against
///   live), upstream's version where upstream moved the file since `start`, else its own
///   theirs, which nothing moved. It drops, keeping the draft's version, only once that
///   theirs equals the draft's version or is back to the base.
fn merge_draft(
    start: &Tree,
    draft: &Draft,
    held: &[FileConflict],
    upstream: &Upstream,
) -> (Tree, Vec<FileConflict>) {
    let open: Vec<&FileConflict> = held
        .iter()
        .filter(|c| same(draft.tree.get(&c.path), c.ours.as_ref()))
        .collect();
    let mut measured = start.clone();
    let rebases = open.iter().filter(|c| {
        c.source == ConflictSource::Rebase && same(start.get(&c.path), c.theirs.as_ref())
    });
    for c in rebases {
        match &c.base {
            Some(entry) => measured.insert(c.path.clone(), entry.clone()),
            None => {
                measured.remove(&c.path);
            }
        }
    }
    let merge = three_way(&measured, &draft.tree, &upstream.tree);
    let mut tree = merge.tree;
    let mut conflicts: BTreeMap<String, FileConflict> = merge
        .conflicts
        .into_iter()
        .map(|c| (c.path.clone(), c))
        .collect();
    // An upstream conflict the draft already settled is not asked again: on the files'
    // version (a resolution carried over from an earlier rebase), or by a choice the draft
    // made between these very sides that its tree still holds (an earlier deploy asked the
    // same question, and this newer one left the file as that one had it).
    let unsettled = upstream.conflicts.iter().filter(|c| {
        !same(tree.get(&c.path), c.theirs.as_ref())
            && !draft
                .resolutions
                .iter()
                .any(|r| r.answers(c) && r.holds_in(&tree))
    });
    for c in unsettled {
        conflicts
            .entry(c.path.clone())
            .or_insert_with(|| FileConflict {
                ours: tree.get(&c.path).cloned(),
                ..c.clone()
            });
    }
    let reverts = open.iter().filter(|c| c.source == ConflictSource::Revert);
    for c in reverts {
        let path = c.path.as_str();
        let theirs = match upstream.conflicts.iter().find(|u| u.path == path) {
            Some(raised) => raised.theirs.clone(),
            None if same(upstream.tree.get(path), start.get(path)) => c.theirs.clone(),
            None => upstream.tree.get(path).cloned(),
        };
        match &c.ours {
            Some(entry) => tree.insert(path.to_owned(), entry.clone()),
            None => {
                tree.remove(path);
            }
        }
        if same(theirs.as_ref(), c.ours.as_ref()) || same(theirs.as_ref(), c.base.as_ref()) {
            conflicts.remove(path);
        } else {
            conflicts.insert(
                path.to_owned(),
                FileConflict {
                    theirs,
                    ..(*c).clone()
                },
            );
        }
    }
    (tree, conflicts.into_values().collect())
}

/// The paths whose version differs between two trees, in path order.
fn changed_paths(a: &Tree, b: &Tree) -> Vec<String> {
    b.changes_from(a).paths()
}
