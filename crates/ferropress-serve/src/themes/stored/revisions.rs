//! Creating revisions: a theme's first one with its `ThemeState`
//! ([`StoredThemes::create_lineage`]), and every later one in the one guarded transaction
//! that moves `live` ([`StoredThemes::commit_revision`], section 11.3).

use std::collections::BTreeMap;

use ferropress_core::actor::Actor;
use ferropress_core::theme_audit::{self, ChangeTarget, ThemeAction, ThemeChange};
use ferropress_core::theme_editor::ThemeEditor;
use ferropress_core::txn::{Guard, GuardValue, RowRef};
use ferropress_core::value::{FieldMap, ObjectId, Value};
use serde_json::Value as Json;

use super::blobs::{Staged, ref_deltas, ref_deltas_of, stage_refs, write_missing};
use super::commit::{Attempt, Outcome, Plan, Role, commit, retrying};
use super::error::{Result, StoredThemeError};
use super::limits::check_tree;
use super::records::{
    BASE_TYPE, DRAFT_TYPE, Draft, Origin, REVISION_TYPE, RevertMode, Revision, STATE_TYPE, Source,
    ThemeBase, ThemeState, opt_json, opt_time, s,
};
use super::resolutions::{ConflictResolution, in_force};
use super::tree::{Changes, Tree};
use super::{StoredThemes, now_ms};
use crate::themes::files::ThemeFiles;

/// A new revision's lineage fields (section 11.2), everything but its number, parent, tree
/// and change lists, which the commit computes.
///
/// The author can't be set by hand, so a revision can't name a person nobody checked for
/// `ManageThemes`:
///
/// ```compile_fail,E0451
/// use ferropress_core::actor::{Actor, Credential};
/// use ferropress_core::value::ObjectId;
/// use ferropress_serve::themes::stored::{RevisionMeta, Source};
///
/// let unchecked = Actor { user: ObjectId(1), name: "eve".into(), credential: Credential::Session };
/// let meta = RevisionMeta {
///     author: Some(unchecked),
///     ..RevisionMeta::system(Source::Admin, "", "")
/// };
/// ```
#[derive(Debug, Clone, PartialEq)]
pub struct RevisionMeta {
    pub source: Source,
    /// The file base the tree sits on; `""` for a store-owned theme.
    pub base_hash: String,
    pub message: String,
    /// Who made it; `None` for the system (a deploy). A person's revision records their
    /// name and token, links its `author` and writes its `ThemeChange` audit row, all in
    /// the transaction that creates it. Private, so only [`by`](Self::by), from a
    /// [`ThemeEditor`], can set it; read it with [`author`](Self::author).
    author: Option<Actor>,
    pub reverted_to: u64,
    pub revert_mode: Option<RevertMode>,
    pub deploy: Option<Json>,
    pub forked_from_theme: String,
    pub forked_from: Option<Json>,
}

impl RevisionMeta {
    /// A revision `editor` made, of `source`, on `base_hash`. Only a
    /// [`ThemeEditor`] (a caller holding `ManageThemes`) can author a revision.
    pub fn by(editor: &ThemeEditor, source: Source, base_hash: &str, message: &str) -> Self {
        Self {
            author: Some(editor.actor().clone()),
            ..Self::system(source, base_hash, message)
        }
    }

    /// A revision the system made (no author), of `source`, on `base_hash`.
    pub fn system(source: Source, base_hash: &str, message: &str) -> Self {
        Self {
            source,
            base_hash: base_hash.to_owned(),
            message: message.to_owned(),
            author: None,
            reverted_to: 0,
            revert_mode: None,
            deploy: None,
            forked_from_theme: String::new(),
            forked_from: None,
        }
    }

    /// Who made it: the checked editor's actor, or `None` for the system.
    pub fn author(&self) -> Option<&Actor> {
        self.author.as_ref()
    }

    /// The audit action a person's revision of this source records.
    fn action(&self) -> ThemeAction {
        match self.source {
            Source::Revert => ThemeAction::Revert,
            Source::Fork => ThemeAction::Fork,
            Source::Import => ThemeAction::Import,
            Source::Deploy | Source::Admin | Source::Mcp | Source::Cli => ThemeAction::Publish,
        }
    }

    fn into_revision(
        self,
        theme_id: &str,
        number: u64,
        parent: u64,
        tree: Tree,
        changes: Changes,
    ) -> Revision {
        Revision {
            id: ObjectId(0),
            theme_id: theme_id.to_owned(),
            number,
            parent,
            source: self.source,
            tree_hash: tree.hash(),
            tree,
            base_hash: self.base_hash,
            changes,
            message: self.message,
            created_at: now_ms(),
            author_name: self
                .author
                .as_ref()
                .map(|a| a.name.clone())
                .unwrap_or_default(),
            via_token: self
                .author
                .as_ref()
                .map(|a| a.credential.via_token())
                .unwrap_or_default(),
            reverted_to: self.reverted_to,
            revert_mode: self.revert_mode,
            deploy: self.deploy,
            forked_from_theme: self.forked_from_theme,
            forked_from: self.forked_from,
            resolutions: Vec::new(),
        }
    }
}

/// What else a new live revision changes on its `ThemeState`, besides `head`, `live` and
/// `rev`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StateChange {
    /// Make this recorded base the newest: a person's choice of other files (section 3.4,
    /// step 5) or an exact revert onto an older base (section 11.4). The choice's time
    /// becomes the newest's stamp (`newest_built_at`) and the base's `newest_since`, so only
    /// a deploy built after it moves the base again (section 3.3). A deploy's new files
    /// become newest when their base is recorded, not through a revision.
    pub newest_base: Option<String>,
    /// Clear a pending rebase: any revision that lands on the newest base leaves none.
    pub clear_pending_rebase: bool,
}

/// A theme's first revision and its lineage head.
#[derive(Debug, Clone, PartialEq)]
pub struct NewLineage {
    pub theme_id: String,
    pub origin: Origin,
    /// The display name, kept for lineage views after a deletion.
    pub name: String,
    /// The first revision's fields (a `deploy` r1 of a file theme, a `fork` or `import` r1
    /// of a store-owned one). Its `base_hash` becomes the newest base.
    pub meta: RevisionMeta,
    pub newest_built_at: Option<i64>,
}

impl StoredThemes {
    /// Start a theme's lineage: create its `ThemeState` and revision 1 (tree `files`) in one
    /// transaction, then store the bytes. The unique `theme_id` means two instances booting
    /// together cannot both create revision 1: the loser gets `conflict`.
    pub async fn create_lineage(
        &self,
        lineage: &NewLineage,
        files: &ThemeFiles,
    ) -> Result<(ThemeState, Revision)> {
        self.create_lineage_with(lineage, files, None).await
    }

    /// [`create_lineage`](Self::create_lineage), recording `base` (a file theme's first
    /// base, whose tree is `files`') in the same transaction, its snapshot's blob references
    /// counted beside the revision's (section 3.3).
    pub(super) async fn create_lineage_with(
        &self,
        lineage: &NewLineage,
        files: &ThemeFiles,
        base: Option<&ThemeBase>,
    ) -> Result<(ThemeState, Revision)> {
        let tree = Tree::of_files(files);
        if let Some(base) = base {
            debug_assert_eq!(base.tree, tree, "a first base is the first revision's tree");
        }
        let bytes: BTreeMap<String, Vec<u8>> = files
            .paths()
            .map(|p| {
                let body = files.get(p).expect("a listed path is in the tree");
                (super::tree::sha256_hex(body), body.to_vec())
            })
            .collect();
        let changes = tree.changes_from(&Tree::new());
        let (tree, changes) = (&tree, &changes);
        let (state, revision) = retrying("create the theme's lineage", move || async move {
            let mut plan = Plan::new();
            let state_op = plan.next_op();
            plan.create(
                Role::State,
                STATE_TYPE,
                FieldMap::from([
                    ("theme_id".to_owned(), s(&lineage.theme_id)),
                    ("origin".to_owned(), s(lineage.origin.as_str())),
                    ("name".to_owned(), s(&lineage.name)),
                    ("head".to_owned(), Value::U64(1)),
                    ("live".to_owned(), Value::U64(1)),
                    ("newest_base".to_owned(), s(&lineage.meta.base_hash)),
                    (
                        "newest_built_at".to_owned(),
                        opt_time(lineage.newest_built_at),
                    ),
                    ("pending_rebase".to_owned(), Value::Null),
                    ("runtime_failures".to_owned(), Value::Null),
                    ("failures_rev".to_owned(), Value::U64(0)),
                    ("deleted_at".to_owned(), Value::Null),
                    ("rev".to_owned(), Value::U64(1)),
                ]),
            );
            let revision = lineage.meta.clone().into_revision(
                &lineage.theme_id,
                1,
                0,
                tree.clone(),
                changes.clone(),
            );
            let revision_op = plan.next_op();
            let row = plan.create_row(Role::Revision, REVISION_TYPE, revision.fields());
            stage_authorship(&mut plan, &lineage.meta, &revision, row, &[]);
            let mut deltas = ref_deltas(None, Some(tree));
            if let Some(base) = base {
                plan.create(Role::Base, BASE_TYPE, base.fields());
                for d in deltas.values_mut() {
                    *d += 1;
                }
            }
            if let Staged::Deleting(sha) =
                stage_refs(self.store.as_ref(), &mut plan, &deltas).await?
            {
                return Ok(Attempt::WaitForSweep(sha));
            }
            Ok(match commit(self.store.as_ref(), plan).await? {
                Outcome::Committed(done) => Attempt::Done((
                    ThemeState {
                        id: done.created_by(state_op),
                        theme_id: lineage.theme_id.clone(),
                        origin: lineage.origin,
                        name: lineage.name.clone(),
                        head: 1,
                        live: 1,
                        newest_base: lineage.meta.base_hash.clone(),
                        newest_built_at: lineage.newest_built_at,
                        pending_rebase: None,
                        runtime_failures: None,
                        failures_rev: 0,
                        deleted_at: None,
                        rev: 1,
                    },
                    Revision {
                        id: done.created_by(revision_op),
                        ..revision
                    },
                )),
                Outcome::RetryObjects => Attempt::Retry,
                Outcome::Lost(_) => {
                    return Err(StoredThemeError::Conflict(format!(
                        "theme {} already has a lineage",
                        lineage.theme_id
                    )));
                }
            })
        })
        .await?;
        write_missing(self.blobs.as_ref(), &revision.tree.blobs(), &bytes).await?;
        Ok((state, revision))
    }

    /// Make `tree` the theme's next revision and its live one, in one transaction guarded on
    /// `state.rev` (section 11.3): the revision gets number `state.head + 1` and parent
    /// `state.live`, `head` and `live` move to it, `rev` is bumped, `consume_draft` (the
    /// draft being published) is deleted guarded on its version, and the blobs' reference
    /// counts follow. `bytes` holds, by SHA-256, any of the tree's blobs that may not be
    /// stored yet; they are written after the commit.
    ///
    /// If `state` is stale (another publish, revert or deploy committed since it was read),
    /// or the draft moved, nothing is written and the result is `conflict`. Because the
    /// number is allocated inside the committing transaction, a failed attempt leaves no
    /// gap; the revision's unique key means no code path can create the same number twice.
    ///
    /// A tree past the per-theme limits ([`check_tree`]) is refused with `invalid_input`
    /// before anything is read or written.
    pub async fn commit_revision(
        &self,
        state: &ThemeState,
        tree: Tree,
        meta: RevisionMeta,
        change: StateChange,
        consume_draft: Option<&Draft>,
        bytes: &BTreeMap<String, Vec<u8>>,
    ) -> Result<Revision> {
        // Whatever made the tree (a publish, a revert, a deploy's merge), a revision is read
        // back through `ThemeFiles::new`, so it must be within the per-theme limits.
        check_tree(&tree)?;
        let parent = self.revision(&state.theme_id, state.live).await?;
        let number = state.head + 1;
        let meta = &meta;
        let mut revision = meta.clone().into_revision(
            &state.theme_id,
            number,
            state.live,
            tree.clone(),
            tree.changes_from(&parent.tree),
        );
        revision.resolutions = self
            .resolutions_for(state, &tree, &parent, meta, consume_draft)
            .await?;
        let deltas = ref_deltas_of(
            consume_draft.map(Draft::blobs).unwrap_or_default(),
            tree.blobs(),
        );
        let chosen_base = match &change.newest_base {
            Some(hash) => match self.base(hash).await? {
                Some(base) if base.theme_id == state.theme_id => Some(base),
                Some(base) => {
                    return Err(StoredThemeError::corrupt(format!(
                        "{} cannot make base {hash} the newest: it is a base of {}",
                        state.theme_id, base.theme_id
                    )));
                }
                None => {
                    return Err(StoredThemeError::corrupt(format!(
                        "{} cannot make base {hash} the newest: no instance recorded it",
                        state.theme_id
                    )));
                }
            },
            None => None,
        };
        let (revision, deltas, change) = (&revision, &deltas, &change);
        let chosen_base = &chosen_base;
        let revision = retrying("commit the revision", move || async move {
            let mut plan = Plan::new();
            let mut patch = FieldMap::from([
                ("head".to_owned(), Value::U64(number)),
                ("live".to_owned(), Value::U64(number)),
                ("rev".to_owned(), Value::U64(state.rev + 1)),
            ]);
            if let Some(base) = chosen_base {
                patch.insert("newest_base".to_owned(), s(&base.tree_hash));
                patch.insert(
                    "newest_built_at".to_owned(),
                    Value::DateTime(revision.created_at),
                );
            }
            if change.clear_pending_rebase {
                patch.insert("pending_rebase".to_owned(), opt_json(&None));
            }
            plan.update_if(
                Role::State,
                STATE_TYPE,
                state.id,
                patch,
                Guard::field_eq("rev", GuardValue::U64(state.rev)),
            );
            if let Some(base) = chosen_base {
                // Serialized by the state's `rev` guard above, as every base write is.
                plan.update(
                    Role::Base,
                    BASE_TYPE,
                    base.id,
                    FieldMap::from([(
                        "newest_since".to_owned(),
                        Value::DateTime(revision.created_at),
                    )]),
                );
            }
            if let Some(draft) = consume_draft {
                plan.delete_if(
                    Role::Draft,
                    DRAFT_TYPE,
                    draft.id,
                    Guard::field_eq("version", GuardValue::U64(draft.version)),
                );
            }
            let revision_op = plan.next_op();
            let row = plan.create_row(Role::Revision, REVISION_TYPE, revision.fields());
            // The draft's audit rows are tied to the revision it becomes. The draft's
            // version guard above is what makes this list complete (`stage_tie`).
            let untied = match consume_draft {
                Some(draft) => theme_audit::untied_rows(self.store.as_ref(), draft.id).await?,
                None => Vec::new(),
            };
            stage_authorship(&mut plan, meta, revision, row, &untied);
            if let Staged::Deleting(sha) =
                stage_refs(self.store.as_ref(), &mut plan, deltas).await?
            {
                return Ok(Attempt::WaitForSweep(sha));
            }
            Ok(match commit(self.store.as_ref(), plan).await? {
                Outcome::Committed(done) => Attempt::Done(Revision {
                    id: done.created_by(revision_op),
                    ..revision.clone()
                }),
                Outcome::RetryObjects => Attempt::Retry,
                Outcome::Lost(role) => return Err(lost(state, consume_draft, number, role)),
            })
        })
        .await?;
        write_missing(self.blobs.as_ref(), &revision.tree.blobs(), bytes).await?;
        Ok(revision)
    }
}

impl StoredThemes {
    /// The conflict resolutions in force in a new revision of `tree` (`super::resolutions`):
    /// those of the revision it replaces (`parent`), of the revision a revert goes back to,
    /// and of the draft it publishes, later ones winning, each kept only while `tree` still
    /// holds the version chosen.
    async fn resolutions_for(
        &self,
        state: &ThemeState,
        tree: &Tree,
        parent: &Revision,
        meta: &RevisionMeta,
        draft: Option<&Draft>,
    ) -> Result<Vec<ConflictResolution>> {
        let reverted_to = match meta.reverted_to {
            0 => None,
            n => Some(self.revision(&state.theme_id, n).await?),
        };
        let none: &[ConflictResolution] = &[];
        // A draft's choices of a side, without the sides it kept to change them.
        let drafts: Vec<ConflictResolution> = draft
            .map(|d| {
                d.resolutions
                    .iter()
                    .filter_map(ConflictResolution::for_revision)
                    .collect()
            })
            .unwrap_or_default();
        Ok(in_force(
            tree,
            &[
                &parent.resolutions,
                reverted_to.as_ref().map_or(none, |r| &r.resolutions),
                &drafts,
            ],
        ))
    }
}

/// Stage what a revision records about its making, beside its create (`row`): for a
/// person's revision, its `author` link and its `ThemeChange` row naming the paths it
/// changed; and, whoever made it, the tie of the consumed draft's audit rows (`untied`) to
/// its number. A system revision (a deploy) has no author and no audit row.
fn stage_authorship(
    plan: &mut Plan,
    meta: &RevisionMeta,
    revision: &Revision,
    row: RowRef,
    untied: &[ObjectId],
) {
    plan.audit(|tx| {
        if let Some(actor) = &meta.author {
            theme_audit::stage_author(tx, REVISION_TYPE, row, actor);
            let change = ThemeChange {
                theme_id: revision.theme_id.clone(),
                action: meta.action(),
                paths: revision.changes.paths(),
                target: ChangeTarget::Revision(revision.number),
            };
            theme_audit::stage(tx, actor, &change, revision.created_at);
        }
        theme_audit::stage_tie(tx, untied, revision.number);
    });
}

/// The `conflict` for a lost revision commit.
fn lost(state: &ThemeState, draft: Option<&Draft>, number: u64, role: Role) -> StoredThemeError {
    let theme = &state.theme_id;
    StoredThemeError::Conflict(match role {
        Role::Draft => format!(
            "the draft of {theme} changed (it is no longer version {})",
            draft.map_or(0, |d| d.version)
        ),
        Role::Revision => format!("revision {number} of {theme} already exists"),
        Role::Audit => format!(
            "the draft of {theme} was already published by another writer; re-read the theme"
        ),
        Role::State | Role::Base | Role::Object | Role::Activation => format!(
            "{theme} moved since it was read at r{} (another publish, revert or deploy \
             committed first); re-read and try again",
            state.live
        ),
    })
}
