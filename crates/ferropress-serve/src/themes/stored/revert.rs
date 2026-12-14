//! Reverting (`docs/design/theme-editing-history.md`, section 11.4): reverting to revision
//! *r* publishes a **new** revision whose content is *r*'s, through the same path as any
//! publish (the gate, the guarded commit, dense numbering, the audit trail). History is
//! never rewritten: from r36, "revert to r32" makes r37, parent r36, source `revert`,
//! `reverted_to` 32.
//!
//! The content is decided by file bases, not by the sources of the revisions in between:
//!
//! - ***r*'s base is the newest base:** the new tree is *r*'s exactly (`exact`).
//! - **It is not:** the caller must choose, and is refused without a mode.
//!   - `edits_only`: *r*'s own edits are rebased from *r*'s base onto the newest base with
//!     the file-level rule of section 3.4. Conflicts go into the draft to resolve, with the
//!     revert recorded on it, and its publish records the revert.
//!   - `exact`: *r*'s tree on *r*'s older base, which the same transaction makes the newest
//!     base again (clearing any pending rebase), so the newer image's instances see their
//!     files as "older" and change nothing on their own (section 3.4, step 5).

use ferropress_core::theme_audit::ThemeAction;
use ferropress_core::theme_editor::ThemeEditor;

use super::StoredThemes;
use super::blobs::load_tree;
use super::error::{Result, StoredThemeError};
use super::limits::refuse_past_limits;
use super::merge::{ConflictSource, FileConflict, conflicts_to_json, three_way};
use super::publish::Published;
use super::records::{Draft, DraftRevert, RevertMode, Revision, Source, ThemeState};
use super::revisions::{RevisionMeta, StateChange};
use super::tree::Tree;
use crate::themes::gate::{self, GateInput, GateSite};

/// What a revert asks for (`revert_theme`'s arguments).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RevertRequest<'a> {
    /// The revision to revert to.
    pub to: u64,
    /// Required when that revision's file base is not the newest; ignored when it is (the
    /// result is then that revision exactly, recorded as `exact`).
    pub mode: Option<RevertMode>,
    /// The revision's message; `""` gives "Reverted to r*N*".
    pub message: &'a str,
    /// Bring the revert into the draft instead of publishing it (to fix a revert the gate
    /// refuses, or to review it first). Refused with `conflict` while a draft exists.
    pub into_draft: bool,
}

/// How a revert ended.
#[derive(Debug, Clone, PartialEq)]
pub enum Reverted {
    /// Published as the next live revision.
    Published(Box<Published>),
    /// Put into the draft, with the revert recorded on it: asked for with `into_draft`, or
    /// an `edits_only` revert whose rebase conflicted (`conflicts` lists those paths).
    IntoDraft {
        draft: Box<Draft>,
        conflicts: Vec<FileConflict>,
    },
}

/// The content a revert produces.
struct Outcome {
    tree: Tree,
    /// The file base the tree sits on.
    base: String,
    mode: RevertMode,
    /// The base the revert makes newest (an `exact` revert onto an older base).
    makes_newest: Option<String>,
    conflicts: Vec<FileConflict>,
}

impl StoredThemes {
    /// Revert the theme to revision `request.to`, as `editor` (module docs). `site` is what
    /// the validation gate renders, as for [`publish`](Self::publish).
    ///
    /// Refused with `invalid_input` when the revision's base is not the newest and no mode
    /// is given (the message names both bases and the revisions that moved it, or the
    /// deploy whose rebase is pending), and when the result is exactly the live revision on
    /// its base (nothing to revert, into the draft or not). An `exact` revert to files equal
    /// to live's on live's own base is that case too, even with a deploy's rebase pending:
    /// keeping the current files over a pending deploy is a choice of files in the draft
    /// (section 3.4, step 5), not a revert. Refused with `rejected` (code `invalid_input`,
    /// the gate's report attached) when the gate fails it (bring it into the draft to fix
    /// it). Refused with `conflict` when the theme moved while the revert committed, or
    /// when it goes into the draft (`into_draft`, or an `edits_only` rebase that conflicted)
    /// while a draft exists. Refused with `invalid_input` when the result would exceed the
    /// theme's limits (an `edits_only` merge of r's files with the newest ones), listing
    /// each limit it breaks. A direct revert leaves an existing draft alone; that draft
    /// then waits for a rebase before it can publish, as after any other publish.
    ///
    /// A revert brought into the draft stays recorded on it through later edits and
    /// resets, and its publish records the revert (section 11.4); discarding the draft
    /// drops it.
    pub async fn revert(
        &self,
        editor: &ThemeEditor,
        theme_id: &str,
        request: RevertRequest<'_>,
        site: &GateSite,
    ) -> Result<Reverted> {
        let state = self.writable_state(theme_id).await?;
        let target = self.revision(theme_id, request.to).await?;
        let outcome = self.revert_outcome(&state, &target, request.mode).await?;
        // An `edits_only` merge can bring r's own files and the newest base's together past
        // the theme's limits (r adds page templates, the newest files add others). Refused
        // here, before the gate or the draft, so neither a published revision nor a draft
        // holds a tree that would not read back.
        refuse_past_limits(
            &outcome.tree,
            &format!(
                "reverting {theme_id} to r{} would exceed the theme's limits: its own files and \
                 the newest ones together are too many",
                target.number
            ),
        )?;
        let live = self.revision(theme_id, state.live).await?;
        // A conflicted rebase's tree holds the newest files at the conflicted paths, so it
        // can equal live's; the conflicts still need the person, in the draft.
        if outcome.conflicts.is_empty()
            && outcome.tree == live.tree
            && outcome.base == live.base_hash
        {
            return Err(StoredThemeError::invalid(format!(
                "r{} of {theme_id} has the same files as live r{}: there is nothing to revert",
                target.number, live.number
            )));
        }
        if request.into_draft || !outcome.conflicts.is_empty() {
            return self
                .revert_into_draft(editor, &state, &target, outcome)
                .await;
        }

        // Ferropress itself may have changed since r was published, and a deploy's
        // revision never went through the gate: validate it as any publish is.
        let input = GateInput {
            theme_id: theme_id.to_owned(),
            live: load_tree(self.blobs.as_ref(), &live.tree).await?,
            draft: load_tree(self.blobs.as_ref(), &outcome.tree).await?,
        };
        let report = gate::validate(input, site).await;
        if !report.passed() {
            return Err(StoredThemeError::Rejected {
                message: format!(
                    "reverting {theme_id} to r{} failed validation; bring the revert into the \
                     draft (into_draft) to fix it",
                    target.number
                ),
                report: Box::new(report),
            });
        }

        let mut meta = RevisionMeta::by(editor, Source::Revert, &outcome.base, request.message);
        meta.reverted_to = target.number;
        meta.revert_mode = Some(outcome.mode);
        if meta.message.is_empty() {
            meta.message = format!("Reverted to r{}", target.number);
        }
        // Either way the result sits on the newest base (the newest already, or made so),
        // so no rebase is left pending.
        let change = StateChange {
            newest_base: outcome.makes_newest,
            clear_pending_rebase: true,
        };
        let revision = self
            .commit_revision(
                &state,
                outcome.tree,
                meta,
                change,
                None,
                &Default::default(),
            )
            .await?;
        Ok(Reverted::Published(Box::new(Published {
            revision,
            report,
        })))
    }

    /// The tree, base and mode reverting to `target` produces, from the theme as `state`
    /// has it.
    async fn revert_outcome(
        &self,
        state: &ThemeState,
        target: &Revision,
        mode: Option<RevertMode>,
    ) -> Result<Outcome> {
        if target.base_hash == state.newest_base {
            return Ok(Outcome {
                tree: target.tree.clone(),
                base: target.base_hash.clone(),
                mode: RevertMode::Exact,
                makes_newest: None,
                conflicts: Vec::new(),
            });
        }
        match mode {
            None => Err(self.mode_required(state, target).await?),
            Some(RevertMode::Exact) => Ok(Outcome {
                tree: target.tree.clone(),
                base: target.base_hash.clone(),
                mode: RevertMode::Exact,
                makes_newest: Some(target.base_hash.clone()),
                conflicts: Vec::new(),
            }),
            Some(RevertMode::EditsOnly) => {
                let from = self.base_tree(&state.theme_id, &target.base_hash).await?;
                let onto = self.base_tree(&state.theme_id, &state.newest_base).await?;
                let merge = three_way(&from, &target.tree, &onto);
                let conflicts = merge
                    .conflicts
                    .into_iter()
                    .map(|c| FileConflict {
                        source: ConflictSource::Revert,
                        ..c
                    })
                    .collect();
                Ok(Outcome {
                    tree: merge.tree,
                    base: state.newest_base.clone(),
                    mode: RevertMode::EditsOnly,
                    makes_newest: None,
                    conflicts,
                })
            }
        }
    }

    /// The `invalid_input` for a revert across bases without a mode: it names *r*'s base,
    /// the newest base, and what moved it (section 11.4: the tool "never guesses").
    async fn mode_required(
        &self,
        state: &ThemeState,
        target: &Revision,
    ) -> Result<StoredThemeError> {
        let after = self
            .list_revisions(
                &state.theme_id,
                super::read::RevisionQuery {
                    limit: usize::try_from(state.head - target.number).unwrap_or(usize::MAX),
                    before: Some(state.head + 1),
                    source: None,
                },
            )
            .await?;
        // Newest first: a revision moved the base when its own differs from its parent's.
        let mut movers: Vec<u64> = after
            .windows(2)
            .filter(|w| w[0].base_hash != w[1].base_hash)
            .map(|w| w[0].number)
            .collect();
        if after
            .last()
            .is_some_and(|r| r.base_hash != target.base_hash)
        {
            movers.push(after.last().map_or(0, |r| r.number));
        }
        movers.sort_unstable();
        let moved = if movers.is_empty() {
            "a deploy whose rebase is still pending".to_owned()
        } else {
            movers
                .iter()
                .map(|n| format!("r{n}"))
                .collect::<Vec<_>>()
                .join(", ")
        };
        Ok(StoredThemeError::InvalidInput {
            message: format!(
                "r{} of {} sits on file base {}, but the newest base is {} (moved by {moved}); \
                 choose a mode: \"edits_only\" re-applies r{}'s edits on the newest files, \
                 \"exact\" brings back r{}'s files too",
                target.number,
                state.theme_id,
                display_base(&target.base_hash),
                display_base(&state.newest_base),
                target.number,
                target.number,
            ),
            field: Some("mode".to_owned()),
            problems: Vec::new(),
        })
    }

    /// Put a revert's result into a new draft, with the revert recorded on it, so its
    /// publish records the revert (section 11.4). Refused with `conflict` if a draft exists.
    async fn revert_into_draft(
        &self,
        editor: &ThemeEditor,
        state: &ThemeState,
        target: &Revision,
        outcome: Outcome,
    ) -> Result<Reverted> {
        let theme_id = state.theme_id.as_str();
        let newest_seen = state.newest_base.clone();
        let revert = DraftRevert {
            to: target.number,
            mode: outcome.mode,
        };
        // `draft` leaves out an opened row a write left at version 0: edit_draft takes it over.
        if let Some(open) = self.draft(theme_id).await? {
            let why = if outcome.conflicts.is_empty() {
                String::new()
            } else {
                format!(
                    " (its edits_only rebase conflicted on {}, so it must go into the draft)",
                    paths_of(&outcome.conflicts)
                )
            };
            return Err(StoredThemeError::Conflict(format!(
                "cannot bring the revert of {theme_id} to r{} into the draft{why}: theme \
                 {theme_id} already has a draft (version {}); publish or discard it first",
                target.number, open.version
            )));
        }
        let conflicts = conflicts_to_json(&outcome.conflicts);
        let edit = |now: &ThemeState, draft: &mut Draft| {
            if now.newest_base != newest_seen {
                return Err(StoredThemeError::Conflict(format!(
                    "newer files were deployed for {theme_id} while reverting; revert again"
                )));
            }
            let paths = outcome.tree.changes_from(&draft.tree).paths();
            draft.tree = outcome.tree.clone();
            draft.revert = Some(revert);
            draft.conflicts = conflicts.clone();
            match &outcome.makes_newest {
                // An exact revert onto an older base publishes onto that base as a person's
                // choice of files does (section 3.4, step 5), guarded on the newest base.
                Some(base) => {
                    draft.chosen_base = base.clone();
                    draft.newest_at_choice = newest_seen.clone();
                }
                None => draft.from_base = outcome.base.clone(),
            }
            Ok(vec![(ThemeAction::Revert, paths)])
        };
        let draft = self
            .edit_draft(
                editor,
                theme_id,
                0,
                "bring the revert into the draft",
                &Default::default(),
                edit,
            )
            .await?;
        Ok(Reverted::IntoDraft {
            draft: Box::new(draft),
            conflicts: outcome.conflicts,
        })
    }
}

/// A base hash as a message shows it: short, or "none" for a store-owned theme's.
fn display_base(hash: &str) -> &str {
    if hash.is_empty() {
        "(none)"
    } else {
        &hash[..hash.len().min(12)]
    }
}

/// The paths of `conflicts`, for a message.
fn paths_of(conflicts: &[FileConflict]) -> String {
    let paths: Vec<&str> = conflicts.iter().map(|c| c.path.as_str()).collect();
    paths.join(", ")
}
