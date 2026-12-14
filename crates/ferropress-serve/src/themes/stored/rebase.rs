//! A deploy's rebase (`docs/design/theme-editing.md`, section 3.4, steps 1 to 4): when an
//! instance's folder is a theme's newest base **N** and the live revision sits on another
//! base **O**, rebase the live tree **L** from O onto N.
//!
//! - L = O (an **unedited** theme): publish N as a `deploy` revision at once, with no gate
//!   and no "older version" hold, as a deploy goes live today (step 3). The one exception
//!   is a file a person chose when resolving a conflict, which the live revision records
//!   (`super::resolutions`): if N takes it back to an older version, the rebase waits, as
//!   for an edited theme.
//! - An edited theme whose merge is clean and brings nothing older back: run the
//!   validation gate on the merged tree, and publish it as a `deploy` revision marked
//!   merged if it passes (Q1). If it fails, the rebase waits, its reason the gate's errors.
//!   A merge past the per-theme limits (`super::limits::tree_problems`) waits the same way
//!   without reaching the gate, its reason those limits.
//! - Otherwise (conflicts, or files going back to a version an earlier base had): change
//!   nothing live; record `pending_rebase = { from_base: O, onto: N }` (step 4). What it
//!   holds is computed when read ([`StoredThemes::pending_rebase`]), from the live tree and
//!   the recorded bases, so it never goes stale.
//!
//! Every write is guarded on `ThemeState.rev`. When several instances boot on N together,
//! one wins; the others lose the guard, re-read, and find the work done.
//!
//! **Retrying after a publish.** Section 3.4 retries a pending rebase after every publish
//! or revert. With the publish guards as built (section 4.1), every publish or revert that
//! can commit while a rebase is pending lands on the newest base (a draft rebased onto it,
//! an `edits_only` revert) or makes another base newest (a person's choice of files, an
//! `exact` revert); each clears the pending rebase in its own transaction, and nothing is
//! left to retry. A hold the gate alone caused is tried again at each boot on the newest
//! base, since the gate may pass now; a hold for conflicts or older versions waits for a
//! person.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Value as Json, json};

use ferropress_core::txn::{Guard, GuardValue};
use ferropress_core::value::{FieldMap, Value};

use super::StoredThemes;
use super::blobs::read_entry;
use super::commit::{Outcome, Plan, Role, commit};
use super::error::{Result, StoredThemeError};
use super::limits::tree_problems;
use super::merge::{FileConflict, Merge, older_versions, same, three_way};
use super::records::{Revision, STATE_TYPE, Source, ThemeBase, ThemeState};
use super::revisions::{RevisionMeta, StateChange};
use super::tree::Tree;
use crate::themes::files::ThemeFiles;
use crate::themes::gate::{self, GateInput, GateReport, GateSite, Issue};

/// How many times a rebase re-reads and decides again after another writer moved the
/// theme under it, before reporting a conflict.
const MAX_ATTEMPTS: u32 = 16;

/// A gate error that held a clean rebase (section 3.4, step 3: "treat it as a conflict
/// whose reason is the validation error"), as the pending rebase records it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RebaseProblem {
    pub check: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page: Option<String>,
    pub message: String,
}

impl RebaseProblem {
    fn errors_of(report: &GateReport) -> Vec<Self> {
        report.errors().map(|(_, issue)| Self::of(issue)).collect()
    }

    fn of(issue: &Issue) -> Self {
        Self {
            check: issue.check.clone(),
            path: issue.path.clone(),
            line: issue.line,
            page: issue.page.clone(),
            message: issue.message.clone(),
        }
    }
}

/// A rebase waiting for a person (section 3.4, step 4), computed from the live tree and the
/// recorded bases when read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingRebase {
    /// The base the live revision sits on (O).
    pub from_base: String,
    /// The newest base it waits to be rebased onto (N).
    pub onto: String,
    /// The merged tree: the live tree with every file the deploy changed and the live
    /// edits did not; a conflicted file keeps its live version until resolved.
    pub merge: Merge,
    /// The files the merge takes from N that go back to a version (or absence) an earlier
    /// base had: "older version", for a person to check.
    pub older_versions: Vec<String>,
    /// The gate errors, or the per-theme limits broken, that held an otherwise clean merge;
    /// empty when conflicts or older versions held it.
    pub rejected: Vec<RebaseProblem>,
}

impl PendingRebase {
    /// The paths both sides changed differently.
    pub fn conflicts(&self) -> &[FileConflict] {
        &self.merge.conflicts
    }
}

/// What a deploy's rebase did.
#[derive(Debug, Clone, PartialEq)]
pub enum RebaseOutcome {
    /// The live revision already sits on N (step 1).
    UpToDate,
    /// N is not (or no longer) the theme's newest base: nothing to do here (step 5).
    NotNewest,
    /// A rebase onto N was already pending; nothing changed.
    AlreadyPending,
    /// N (an unedited theme) or the merge (an edited one) went live as this `deploy`
    /// revision; `report` is the gate's, for a merge (both boxed: they are large).
    Published {
        revision: Box<Revision>,
        report: Option<Box<GateReport>>,
    },
    /// The rebase waits for a person (step 4).
    Held(PendingRebase),
}

/// The `{ from_base, onto }` a state's `pending_rebase` records, if any.
pub(super) fn pending_of(state: &ThemeState) -> Result<Option<(String, String)>> {
    let Some(pending) = &state.pending_rebase else {
        return Ok(None);
    };
    let field = |key: &str| {
        pending
            .get(key)
            .and_then(Json::as_str)
            .map(str::to_owned)
            .ok_or_else(|| {
                StoredThemeError::corrupt(format!(
                    "the pending rebase of {} has no {key}",
                    state.theme_id
                ))
            })
    };
    Ok(Some((field("from_base")?, field("onto")?)))
}

/// The gate errors a state's pending rebase records (empty if none, or none is pending).
fn rejected_of(state: &ThemeState) -> Result<Vec<RebaseProblem>> {
    match state
        .pending_rebase
        .as_ref()
        .and_then(|p| p.get("rejected"))
    {
        None | Some(Json::Null) => Ok(Vec::new()),
        Some(list) => serde_json::from_value(list.clone()).map_err(|e| {
            StoredThemeError::corrupt(format!(
                "the pending rebase of {} has a malformed rejection: {e}",
                state.theme_id
            ))
        }),
    }
}

/// The pieces of a rebase of the live tree from its base onto another.
struct Rebase {
    from: ThemeBase,
    merge: Merge,
    older_versions: Vec<String>,
}

impl StoredThemes {
    /// Run a deploy's rebase of `theme_id` onto `onto`, this instance's folder (`files`),
    /// which it has recorded as a base (module docs). `site` is what the gate renders for an
    /// edited theme's merge.
    pub(super) async fn rebase_at_boot(
        &self,
        theme_id: &str,
        onto: &ThemeBase,
        files: &ThemeFiles,
        site: &GateSite,
    ) -> Result<RebaseOutcome> {
        let bytes = super::boot::bytes_by_sha(files);
        for _ in 0..MAX_ATTEMPTS {
            let state = self.writable_state(theme_id).await?;
            if state.newest_base != onto.tree_hash {
                return Ok(RebaseOutcome::NotNewest);
            }
            let live = self.revision(theme_id, state.live).await?;
            if live.base_hash == onto.tree_hash {
                return Ok(RebaseOutcome::UpToDate);
            }
            let pending =
                pending_of(&state)? == Some((live.base_hash.clone(), onto.tree_hash.clone()));
            // A hold for conflicts or older versions stands until someone resolves it. A hold
            // the gate alone caused is tried again: the gate may pass now (an upgrade, a
            // changed theme option).
            if pending && rejected_of(&state)?.is_empty() {
                return Ok(RebaseOutcome::AlreadyPending);
            }
            let rebase = self.rebase_live(&live, onto).await?;
            // A theme whose live tree is exactly its files follows them, unless a file the
            // deploy takes back to an older version is one a person chose at a conflict: that
            // file was decided by a person, so it waits for one (`super::resolutions`).
            let unedited = live.tree == rebase.from.tree
                && !rebase
                    .older_versions
                    .iter()
                    .any(|path| live.resolutions.iter().any(|r| &r.path == path));
            let clean = rebase.merge.is_clean() && rebase.older_versions.is_empty();
            let past_limits = tree_problems(&rebase.merge.tree);
            let attempt = if unedited {
                self.publish_deploy(&state, onto, onto.tree.clone(), false, &bytes, None)
                    .await?
            } else if !clean {
                self.hold(&state, &live, onto, rebase, Vec::new()).await?
            } else if !past_limits.is_empty() {
                // A clean merge can still be past the theme's limits (the live edits add page
                // templates, the deploy adds others). It could not be loaded, let alone
                // published, so it holds as a gate failure does, its reason those limits.
                let rejected = past_limits.iter().map(RebaseProblem::of).collect();
                self.hold(&state, &live, onto, rebase, rejected).await?
            } else {
                let input = GateInput {
                    theme_id: theme_id.to_owned(),
                    live: super::blobs::load_tree(self.blobs.as_ref(), &live.tree).await?,
                    draft: self.merged_files(&rebase.merge.tree, onto, &bytes).await?,
                };
                let report = gate::validate(input, site).await;
                if report.passed() {
                    let tree = rebase.merge.tree.clone();
                    self.publish_deploy(&state, onto, tree, true, &bytes, Some(Box::new(report)))
                        .await?
                } else {
                    let rejected = RebaseProblem::errors_of(&report);
                    self.hold(&state, &live, onto, rebase, rejected).await?
                }
            };
            if let Some(outcome) = attempt {
                return Ok(outcome);
            }
        }
        Err(StoredThemeError::Conflict(format!(
            "{theme_id} kept moving while its deploy rebase ran ({MAX_ATTEMPTS} attempts)"
        )))
    }

    /// The pending rebase of `theme_id`, computed now from its live tree and recorded bases,
    /// or `None` if none is pending.
    pub async fn pending_rebase(&self, theme_id: &str) -> Result<Option<PendingRebase>> {
        let Some(state) = self.state(theme_id).await? else {
            return Ok(None);
        };
        let Some((from_base, onto)) = pending_of(&state)? else {
            return Ok(None);
        };
        let live = self.revision(theme_id, state.live).await?;
        let onto_base = self.recorded_base(theme_id, &onto).await?;
        let rebase = self.rebase_live(&live, &onto_base).await?;
        let rejected = rejected_of(&state)?;
        Ok(Some(PendingRebase {
            from_base,
            onto,
            merge: rebase.merge,
            older_versions: rebase.older_versions,
            rejected,
        }))
    }

    /// The recorded base `hash` of `theme_id`, which must exist (a revision or a pending
    /// rebase names it).
    pub(super) async fn recorded_base(&self, theme_id: &str, hash: &str) -> Result<ThemeBase> {
        self.base(hash).await?.ok_or_else(|| {
            StoredThemeError::corrupt(format!(
                "{theme_id} names base {hash}, which is not recorded"
            ))
        })
    }

    /// Rebase `live`'s tree from its base onto `onto`, with the "older version" check.
    async fn rebase_live(&self, live: &Revision, onto: &ThemeBase) -> Result<Rebase> {
        let from = self.recorded_base(&live.theme_id, &live.base_hash).await?;
        let merge = three_way(&from.tree, &live.tree, &onto.tree);
        let older_versions = self.older_versions(&merge, &from, onto).await?;
        Ok(Rebase {
            from,
            merge,
            older_versions,
        })
    }

    /// The files of `merge` (a rebase from `from` onto `onto`) that go back to a version an
    /// earlier base had (section 3.4, step 3). "Earlier" is the order in which bases became
    /// newest (`newest_since`). When both bases carry a build stamp the order is known
    /// (section 3.3, Q11), and nothing is held.
    pub(super) async fn older_versions(
        &self,
        merge: &Merge,
        from: &ThemeBase,
        onto: &ThemeBase,
    ) -> Result<Vec<String>> {
        if from.built_at.is_some() && onto.built_at.is_some() {
            return Ok(Vec::new());
        }
        let bases = self.bases(&from.theme_id).await?;
        let earlier: Vec<&Tree> = bases
            .iter()
            .filter(|b| b.tree_hash != from.tree_hash && b.tree_hash != onto.tree_hash)
            .filter(|b| match (b.newest_since, from.newest_since) {
                (Some(b), Some(f)) => b < f,
                (Some(_), None) => true,
                (None, _) => false,
            })
            .map(|b| &b.tree)
            .collect();
        Ok(older_versions(merge, &from.tree, &onto.tree, &earlier))
    }

    /// The bytes of `tree`, a merge onto `onto`: a file at N's version from this instance's
    /// folder (`bytes`), any other from its blob.
    async fn merged_files(
        &self,
        tree: &Tree,
        onto: &ThemeBase,
        bytes: &BTreeMap<String, Vec<u8>>,
    ) -> Result<ThemeFiles> {
        let mut files = BTreeMap::new();
        for (path, entry) in tree.iter() {
            let body = match bytes.get(&entry.sha256) {
                Some(body) if same(onto.tree.get(path), Some(entry)) => body.clone(),
                _ => read_entry(self.blobs.as_ref(), path, entry).await?,
            };
            files.insert(path.to_owned(), body);
        }
        ThemeFiles::new(files).map_err(StoredThemeError::corrupt)
    }

    /// Commit `tree` on base `onto` as a `deploy` revision (no author), clearing any pending
    /// rebase. `None` when another writer moved the theme first (re-read and decide again).
    async fn publish_deploy(
        &self,
        state: &ThemeState,
        onto: &ThemeBase,
        tree: Tree,
        merged: bool,
        bytes: &BTreeMap<String, Vec<u8>>,
        report: Option<Box<GateReport>>,
    ) -> Result<Option<RebaseOutcome>> {
        let message = if merged {
            "Merged the live edits onto newly deployed files"
        } else {
            "Deployed new files"
        };
        let mut meta = RevisionMeta::system(Source::Deploy, &onto.tree_hash, message);
        meta.deploy = Some(json!({
            "base_hash": onto.tree_hash,
            "first_boot_at": onto.first_seen,
            "merged": merged,
        }));
        let change = StateChange {
            newest_base: None,
            clear_pending_rebase: true,
        };
        match self
            .commit_revision(state, tree, meta, change, None, bytes)
            .await
        {
            Ok(revision) => Ok(Some(RebaseOutcome::Published {
                revision: Box::new(revision),
                report,
            })),
            Err(StoredThemeError::Conflict(_)) => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// Record the rebase from `live`'s base onto `onto` as pending (step 4), guarded on
    /// `state.rev`, and log which files hold it. `None` when another writer moved the theme
    /// first.
    async fn hold(
        &self,
        state: &ThemeState,
        live: &Revision,
        onto: &ThemeBase,
        rebase: Rebase,
        rejected: Vec<RebaseProblem>,
    ) -> Result<Option<RebaseOutcome>> {
        let same_hold = pending_of(state)?
            == Some((live.base_hash.clone(), onto.tree_hash.clone()))
            && rejected_of(state)? == rejected;
        if same_hold {
            // The gate refused it again for the same reasons: nothing to record.
            return Ok(Some(RebaseOutcome::AlreadyPending));
        }
        let mut pending = json!({ "from_base": live.base_hash, "onto": onto.tree_hash });
        if !rejected.is_empty() {
            pending["rejected"] = serde_json::to_value(&rejected)
                .map_err(|e| StoredThemeError::corrupt(e.to_string()))?;
        }
        let mut plan = Plan::new();
        plan.update_if(
            Role::State,
            STATE_TYPE,
            state.id,
            FieldMap::from([
                ("pending_rebase".to_owned(), Value::Json(pending)),
                ("rev".to_owned(), Value::U64(state.rev + 1)),
            ]),
            Guard::field_eq("rev", GuardValue::U64(state.rev)),
        );
        match commit(self.store.as_ref(), plan).await? {
            Outcome::Committed(_) => {}
            Outcome::Lost(_) | Outcome::RetryObjects => return Ok(None),
        }
        let conflicts: Vec<&str> = rebase
            .merge
            .conflicts
            .iter()
            .map(|c| c.path.as_str())
            .collect();
        tracing::warn!(
            theme = %state.theme_id,
            from_base = %live.base_hash,
            onto = %onto.tree_hash,
            conflicts = ?conflicts,
            older_versions = ?rebase.older_versions,
            rejected = ?rejected.iter().map(|p| &p.message).collect::<Vec<_>>(),
            "newly deployed theme files wait for a person: the live revision keeps serving"
        );
        Ok(Some(RebaseOutcome::Held(PendingRebase {
            from_base: live.base_hash.clone(),
            onto: onto.tree_hash.clone(),
            merge: rebase.merge,
            older_versions: rebase.older_versions,
            rejected,
        })))
    }
}
