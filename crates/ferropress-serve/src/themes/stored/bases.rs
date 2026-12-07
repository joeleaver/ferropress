//! File bases (`docs/design/theme-editing.md`, section 3.3): reading the recorded bases, and
//! recording a new one, or a seen one becoming newest by its build stamp, each in one
//! transaction guarded on the theme's `ThemeState.rev`.
//!
//! A base's bytes are snapshotted as blobs, counted in their `ThemeObject` rows in the
//! commit that records it and written after it (the writer protocol, section 11.8). Every
//! boot on a recorded base writes any of its blobs that are missing (a writer that crashed
//! between its commit and its byte write): **snapshot byte repair**.

use std::collections::BTreeMap;

use ferropress_core::query::{Compare, FilterSpec};
use ferropress_core::txn::{Guard, GuardValue};
use ferropress_core::value::{FieldMap, ObjectId, Value};

use super::blobs::{Staged, ref_deltas, stage_refs, write_missing};
use super::commit::{Attempt, Outcome, Plan, Role, commit, retrying};
use super::error::Result;
use super::records::{BASE_TYPE, STATE_TYPE, ThemeBase, ThemeState, opt_time, s, type_name};
use super::tree::Tree;
use super::{StoredThemes, now_ms};

/// Whether a write that is guarded on a theme's state committed, or lost to another writer
/// (re-read and decide again).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Guarded {
    Committed,
    Lost,
}

impl StoredThemes {
    /// The recorded base whose tree hash is `tree_hash`, if any instance recorded it.
    pub async fn base(&self, tree_hash: &str) -> Result<Option<ThemeBase>> {
        self.find_one(BASE_TYPE, "tree_hash", tree_hash)
            .await?
            .as_ref()
            .map(ThemeBase::from_row)
            .transpose()
    }

    /// Every base recorded for `theme_id`, oldest first (by when it was first seen).
    pub async fn bases(&self, theme_id: &str) -> Result<Vec<ThemeBase>> {
        let rows = self
            .store
            .filter(FilterSpec {
                type_name: type_name(BASE_TYPE),
                field: "theme_id".to_owned(),
                op: Compare::Eq,
                value: s(theme_id),
                limit: None,
            })
            .await?;
        let mut bases = rows
            .iter()
            .map(ThemeBase::from_row)
            .collect::<Result<Vec<_>>>()?;
        bases.sort_by(|a, b| (a.first_seen, &a.tree_hash).cmp(&(b.first_seen, &b.tree_hash)));
        Ok(bases)
    }

    /// Record `tree` (hash `hash`), never seen before, as a base of `state`'s theme, guarded
    /// on `state.rev`. With `newest`, it becomes the theme's newest base in the same
    /// transaction, its stamp `built_at` the newest's. Its bytes (`bytes`, by SHA-256) are
    /// written after the commit.
    pub(super) async fn record_base(
        &self,
        state: &ThemeState,
        tree: &Tree,
        built_at: Option<i64>,
        newest: bool,
        bytes: &BTreeMap<String, Vec<u8>>,
    ) -> Result<Guarded> {
        let now = now_ms();
        let base = ThemeBase {
            id: ObjectId(0),
            tree_hash: tree.hash(),
            theme_id: state.theme_id.clone(),
            tree: tree.clone(),
            first_seen: now,
            newest_since: newest.then_some(now),
            built_at,
        };
        let deltas = ref_deltas(None, Some(tree));
        let (base, deltas) = (&base, &deltas);
        let outcome = retrying("record the file base", move || async move {
            let mut plan = Plan::new();
            let mut patch = FieldMap::from([("rev".to_owned(), Value::U64(state.rev + 1))]);
            if newest {
                patch.insert("newest_base".to_owned(), s(&base.tree_hash));
                patch.insert("newest_built_at".to_owned(), opt_time(built_at));
            }
            plan.update_if(
                Role::State,
                STATE_TYPE,
                state.id,
                patch,
                Guard::field_eq("rev", GuardValue::U64(state.rev)),
            );
            plan.create(Role::Base, BASE_TYPE, base.fields());
            if let Staged::Deleting(sha) =
                stage_refs(self.store.as_ref(), &mut plan, deltas).await?
            {
                return Ok(Attempt::WaitForSweep(sha));
            }
            Ok(match commit(self.store.as_ref(), plan).await? {
                Outcome::Committed(_) => Attempt::Done(Guarded::Committed),
                Outcome::RetryObjects => Attempt::Retry,
                Outcome::Lost(_) => Attempt::Done(Guarded::Lost),
            })
        })
        .await?;
        if outcome == Guarded::Committed {
            write_missing(self.blobs.as_ref(), &tree.blobs(), bytes).await?;
        }
        Ok(outcome)
    }

    /// Make the recorded `base` the theme's newest again because its build stamp `built_at`
    /// is newer than the newest's (section 3.3, Q11), guarded on `state.rev`. The base keeps
    /// the stamp it was first recorded with, unless it had none.
    pub(super) async fn promote_base(
        &self,
        state: &ThemeState,
        base: &ThemeBase,
        built_at: i64,
    ) -> Result<Guarded> {
        let now = now_ms();
        let mut plan = Plan::new();
        plan.update_if(
            Role::State,
            STATE_TYPE,
            state.id,
            FieldMap::from([
                ("rev".to_owned(), Value::U64(state.rev + 1)),
                ("newest_base".to_owned(), s(&base.tree_hash)),
                ("newest_built_at".to_owned(), Value::DateTime(built_at)),
            ]),
            Guard::field_eq("rev", GuardValue::U64(state.rev)),
        );
        let mut patch = FieldMap::from([("newest_since".to_owned(), Value::DateTime(now))]);
        if base.built_at.is_none() {
            patch.insert("built_at".to_owned(), Value::DateTime(built_at));
        }
        // Serialized by the state's `rev` guard above, as every base write is.
        plan.update(Role::Base, BASE_TYPE, base.id, patch);
        Ok(match commit(self.store.as_ref(), plan).await? {
            Outcome::Committed(_) => Guarded::Committed,
            Outcome::Lost(_) | Outcome::RetryObjects => Guarded::Lost,
        })
    }

    /// Snapshot byte repair: write any blob of the recorded `base` that is missing, from
    /// this instance's folder (`bytes`, by SHA-256, the same tree). Returns how many it
    /// wrote.
    pub(super) async fn repair_base_bytes(
        &self,
        base: &ThemeBase,
        bytes: &BTreeMap<String, Vec<u8>>,
    ) -> Result<usize> {
        let mut repaired = 0;
        for sha in base.tree.blobs() {
            let key = super::blobs::blob_key(sha);
            if self.blobs.exists(&key).await? {
                continue;
            }
            let body = bytes.get(sha).ok_or_else(|| {
                super::error::StoredThemeError::corrupt(format!(
                    "base {} names blob {sha}, which this instance's folder lacks",
                    base.tree_hash
                ))
            })?;
            self.blobs.put(&key, body.clone()).await?;
            repaired += 1;
        }
        Ok(repaired)
    }
}
