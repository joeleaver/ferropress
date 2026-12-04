//! Creating revisions: a theme's first one with its `ThemeState`
//! ([`StoredThemes::create_lineage`]), and every later one in the one guarded transaction
//! that moves `live` ([`StoredThemes::commit_revision`], section 11.3).

use std::collections::BTreeMap;

use ferropress_core::query::Edge;
use ferropress_core::txn::{Guard, GuardValue};
use ferropress_core::value::{FieldMap, ObjectId, Value};
use serde_json::Value as Json;

use super::blobs::{Staged, ref_deltas, stage_refs, write_missing};
use super::commit::{Attempt, Outcome, Plan, Role, commit, retrying};
use super::error::{Result, StoredThemeError};
use super::records::{
    AUTHOR_FIELD, Actor, DRAFT_TYPE, Draft, Origin, REVISION_TYPE, RevertMode, Revision,
    STATE_TYPE, Source, ThemeState, opt_json, opt_time, s, type_name,
};
use super::tree::{Changes, Tree};
use super::{StoredThemes, now_ms};
use crate::themes::files::ThemeFiles;

/// A new revision's lineage fields (section 11.2), everything but its number, parent, tree
/// and change lists, which the commit computes.
#[derive(Debug, Clone, PartialEq)]
pub struct RevisionMeta {
    pub source: Source,
    /// The file base the tree sits on; `""` for a store-owned theme.
    pub base_hash: String,
    pub message: String,
    /// The author's user, linked after the commit; `None` for the system (a deploy).
    pub author: Option<ObjectId>,
    pub author_name: String,
    pub via_token: String,
    pub reverted_to: u64,
    pub revert_mode: Option<RevertMode>,
    pub deploy: Option<Json>,
    pub forked_from_theme: String,
    pub forked_from: Option<Json>,
}

impl RevisionMeta {
    /// A revision `actor` made, of `source`, on `base_hash`.
    pub fn by(actor: &Actor, source: Source, base_hash: &str, message: &str) -> Self {
        Self {
            author: actor.user,
            author_name: actor.name.clone(),
            via_token: actor.via_token.clone(),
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
            author_name: String::new(),
            via_token: String::new(),
            reverted_to: 0,
            revert_mode: None,
            deploy: None,
            forked_from_theme: String::new(),
            forked_from: None,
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
            author_name: self.author_name,
            via_token: self.via_token,
            reverted_to: self.reverted_to,
            revert_mode: self.revert_mode,
            deploy: self.deploy,
            forked_from_theme: self.forked_from_theme,
            forked_from: self.forked_from,
        }
    }
}

/// What else a new live revision changes on its `ThemeState`, besides `head`, `live` and
/// `rev`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StateChange {
    /// Make this base the newest (a person's choice of older files, an exact revert onto
    /// an older base, a deploy's new files; sections 3.4 and 11.4).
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
        let tree = Tree::of_files(files);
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
            plan.create(Role::Revision, REVISION_TYPE, revision.fields());
            if let Staged::Deleting(sha) = stage_refs(
                self.store.as_ref(),
                &mut plan,
                &ref_deltas(None, Some(tree)),
            )
            .await?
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
        self.after_commit(&revision, &bytes, lineage.meta.author)
            .await?;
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
    pub async fn commit_revision(
        &self,
        state: &ThemeState,
        tree: Tree,
        meta: RevisionMeta,
        change: StateChange,
        consume_draft: Option<&Draft>,
        bytes: &BTreeMap<String, Vec<u8>>,
    ) -> Result<Revision> {
        let parent = self.revision(&state.theme_id, state.live).await?;
        let number = state.head + 1;
        let author = meta.author;
        let revision = meta.into_revision(
            &state.theme_id,
            number,
            state.live,
            tree.clone(),
            tree.changes_from(&parent.tree),
        );
        let deltas = ref_deltas(consume_draft.map(|d| &d.tree), Some(&tree));
        let (revision, deltas, change) = (&revision, &deltas, &change);
        let revision = retrying("commit the revision", move || async move {
            let mut plan = Plan::new();
            let mut patch = FieldMap::from([
                ("head".to_owned(), Value::U64(number)),
                ("live".to_owned(), Value::U64(number)),
                ("rev".to_owned(), Value::U64(state.rev + 1)),
            ]);
            if let Some(base) = &change.newest_base {
                patch.insert("newest_base".to_owned(), s(base));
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
            if let Some(draft) = consume_draft {
                plan.delete_if(
                    Role::Draft,
                    DRAFT_TYPE,
                    draft.id,
                    Guard::field_eq("version", GuardValue::U64(draft.version)),
                );
            }
            let revision_op = plan.next_op();
            plan.create(Role::Revision, REVISION_TYPE, revision.fields());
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
        self.after_commit(&revision, bytes, author).await?;
        Ok(revision)
    }

    /// After a revision committed: store its blobs' bytes (the writer's order, section
    /// 11.8), then link its author.
    ///
    /// The store's transaction has no link operation, so the `author` relation is set just
    /// after the commit. The revision's `author_name` and `via_token`, written in the
    /// commit, are the record of who made it; the relation is the index from the user. If
    /// linking fails, the revision still stands (it is live), so the failure is logged
    /// rather than reported as a failed publish.
    async fn after_commit(
        &self,
        revision: &Revision,
        bytes: &BTreeMap<String, Vec<u8>>,
        author: Option<ObjectId>,
    ) -> Result<()> {
        write_missing(self.blobs.as_ref(), &revision.tree.blobs(), bytes).await?;
        if let Some(user) = author {
            let edge = Edge {
                type_name: type_name(REVISION_TYPE),
                id: revision.id,
                field: AUTHOR_FIELD.to_owned(),
            };
            if let Err(e) = self.store.link(&edge, user, FieldMap::new()).await {
                tracing::warn!(
                    theme = %revision.theme_id,
                    revision = revision.number,
                    error = %e,
                    "linking a theme revision to its author failed; its author_name still records them"
                );
            }
        }
        Ok(())
    }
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
        Role::State | Role::Object => format!(
            "{theme} moved since it was read at r{} (another publish, revert or deploy \
             committed first); re-read and try again",
            state.live
        ),
    })
}
