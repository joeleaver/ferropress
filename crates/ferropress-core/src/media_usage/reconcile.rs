//! Bringing usage sets in line with the holders as they are: the boot backfill of the index
//! for content written before it existed, holders whose references changed meaning (a
//! plugin's settings form, read at boot, now picks media in a field it did not), and
//! pending sets a crash left behind (module docs).

use std::collections::{BTreeSet, HashMap};

use crate::error::{CoreError, Result};
use crate::store::RhypeStore;
use crate::txn::{Conflict, Guard, GuardValue, RowRef, Transaction};
use crate::value::{FieldMap, Object, ObjectId, TypeName, Value};
use crate::{MEDIA_TYPE, MEDIA_USAGE_TYPE};

use super::refs::{MediaRefs, resolve};
use super::write::{WRITE_ATTEMPTS, current_set, key_of, lost_race, set_media, stage_replace};
use super::{HolderKind, PENDING_PREFIX};

/// What [`reconcile_all`] changed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ReconcileReport {
    /// Holders whose usage set was written (created, or replaced because it listed other
    /// media than the holder uses).
    pub rewritten: usize,
    /// Pending sets (a new holder's, never renamed) removed after their holder's set was
    /// made right.
    pub pending_settled: usize,
}

/// Make the usage set of holder `id` list exactly the existing media its row references
/// now (a reference to missing media is left out: there is nothing to protect), without
/// changing the row. Returns whether it wrote. A holder that is gone is left alone: its set
/// went with it.
pub async fn reconcile(
    store: &dyn RhypeStore,
    kind: HolderKind,
    id: ObjectId,
    refs_of: impl Fn(&FieldMap) -> MediaRefs,
) -> Result<bool> {
    let type_name = TypeName::from(kind.type_name());
    let mut last = None;
    for _ in 0..WRITE_ATTEMPTS {
        // The set before the row, as a write reads them (`super::write`). A setting's key
        // is in its row, so its row is read once to learn the key.
        let key = match kind {
            HolderKind::Setting => match store.get(&type_name, id).await {
                Ok(row) => key_of(kind, id, &row.fields),
                Err(CoreError::NotFound { .. }) => return Ok(false),
                Err(e) => return Err(e),
            },
            _ => super::row_key(kind, id),
        };
        let current = current_set(store, &key).await?;
        let row = match store.get(&type_name, id).await {
            Ok(row) => row,
            Err(CoreError::NotFound { .. }) => return Ok(false),
            Err(e) => return Err(e),
        };
        if key_of(kind, id, &row.fields) != key {
            continue; // a setting's key changed in between: read again
        }
        let media = resolve(store, &refs_of(&row.fields)).await?.media;
        let listed = match current {
            Some(set) => set_media(store, set).await?,
            None => BTreeSet::new(),
        };
        if listed == media && (current.is_some() || media.is_empty()) {
            return Ok(false);
        }
        let mut txn = Transaction::new();
        stage_replace(&mut txn, kind, &key, RowRef::Existing(id), current, &media);
        match store.transaction(txn).await {
            Ok(_) => return Ok(true),
            Err(e) if lost_race(&e) => last = Some(e),
            Err(e) => return Err(e),
        }
    }
    Err(last.unwrap_or(CoreError::Conflict(Conflict::Guard { op: 0 })))
}

/// Reconcile every holder of every kind ([`HolderKind::ALL`]), then settle the pending sets
/// found at the start. `refs_of` gives the references of a row of a kind. Reads are batched
/// (one scan per type, one link read for every set), and only a holder whose set differs
/// is reconciled one by one ([`reconcile`]), so a run over an index already in line writes
/// nothing.
pub async fn reconcile_all(
    store: &dyn RhypeStore,
    refs_of: impl Fn(HolderKind, &FieldMap) -> MediaRefs,
) -> Result<ReconcileReport> {
    let usage_type = TypeName::from(MEDIA_USAGE_TYPE);
    let sets = store.scan(&usage_type).await?;
    let set_ids: Vec<ObjectId> = sets.iter().map(|s| s.id).collect();
    let listed: HashMap<String, BTreeSet<ObjectId>> = sets
        .iter()
        .zip(store.get_links_many(&usage_type, &set_ids, "media").await?)
        .filter_map(|(set, media)| match set.get("holder") {
            Some(Value::String(key)) => Some((key.clone(), media.into_iter().collect())),
            _ => None,
        })
        .collect();
    let pending: Vec<(ObjectId, String)> = sets
        .iter()
        .filter_map(|set| match set.get("holder") {
            Some(Value::String(key)) if key.starts_with(PENDING_PREFIX) => {
                Some((set.id, key.clone()))
            }
            _ => None,
        })
        .collect();
    let library = Library::read(store).await?;

    let mut report = ReconcileReport::default();
    for kind in HolderKind::ALL {
        for row in store.scan(&TypeName::from(kind.type_name())).await? {
            let media = library.resolve(&refs_of(kind, &row.fields));
            let set = listed.get(&key_of(kind, row.id, &row.fields));
            let in_line = match set {
                Some(set) => *set == media,
                None => media.is_empty(),
            };
            if !in_line && reconcile(store, kind, row.id, |f| refs_of(kind, f)).await? {
                report.rewritten += 1;
            }
        }
    }

    for (set, key) in pending {
        settle_set(store, set, &key, &refs_of, &mut report).await?;
    }
    Ok(report)
}

/// Reconcile the holder of every usage set that lists `media` (and settle such a set left
/// pending): for a delete the index refused although nothing the holders hold now names
/// the media, which happens when what a holder's fields mean changed (a plugin's settings
/// form no longer picks media in a field) since the set was written.
pub async fn reconcile_users_of(
    store: &dyn RhypeStore,
    media: ObjectId,
    refs_of: impl Fn(HolderKind, &FieldMap) -> MediaRefs,
) -> Result<ReconcileReport> {
    let usage_type = TypeName::from(MEDIA_USAGE_TYPE);
    let sets = store.scan(&usage_type).await?;
    let set_ids: Vec<ObjectId> = sets.iter().map(|s| s.id).collect();
    let listed = store.get_links_many(&usage_type, &set_ids, "media").await?;
    let mut report = ReconcileReport::default();
    for (set, media_of_set) in sets.iter().zip(listed) {
        if !media_of_set.contains(&media) {
            continue;
        }
        if let Some(Value::String(key)) = set.get("holder") {
            settle_set(store, set.id, key, &refs_of, &mut report).await?;
        }
    }
    Ok(report)
}

/// Reconcile the holder of usage set `set` (keyed `key`); a pending set is then removed,
/// guarded on still being pending (the write that made it may rename it meanwhile).
async fn settle_set(
    store: &dyn RhypeStore,
    set: ObjectId,
    key: &str,
    refs_of: &impl Fn(HolderKind, &FieldMap) -> MediaRefs,
    report: &mut ReconcileReport,
) -> Result<()> {
    if let Some((kind, holder)) = holder_of(store, set).await?
        && reconcile(store, kind, holder, |f| refs_of(kind, f)).await?
    {
        report.rewritten += 1;
    }
    if !key.starts_with(PENDING_PREFIX) {
        return Ok(());
    }
    let mut drop = Transaction::new();
    drop.delete_if(
        MEDIA_USAGE_TYPE,
        set,
        Guard::field_eq("holder", GuardValue::String(key.to_owned())),
    );
    match store.transaction(drop).await {
        Ok(_) => report.pending_settled += 1,
        // Renamed or removed meanwhile by the write that made it.
        Err(CoreError::Conflict(_)) => {}
        Err(e) => return Err(e),
    }
    Ok(())
}

/// The holder row a usage set is linked to.
async fn holder_of(
    store: &dyn RhypeStore,
    set: ObjectId,
) -> Result<Option<(HolderKind, ObjectId)>> {
    for kind in HolderKind::ALL {
        let links = store
            .get_links(&crate::query::Edge {
                type_name: TypeName::from(MEDIA_USAGE_TYPE),
                id: set,
                field: kind.field().to_owned(),
            })
            .await?;
        if let Some((id, _)) = links.first() {
            return Ok(Some((kind, *id)));
        }
    }
    Ok(None)
}

/// The media library as one read: each item's id by its `uuid`, for resolving every
/// holder's references without a query each.
struct Library {
    by_uuid: HashMap<String, ObjectId>,
    ids: BTreeSet<u64>,
}

impl Library {
    async fn read(store: &dyn RhypeStore) -> Result<Self> {
        let rows: Vec<Object> = store.scan(&TypeName::from(MEDIA_TYPE)).await?;
        Ok(Self {
            by_uuid: rows
                .iter()
                .filter_map(|m| match m.get("uuid") {
                    Some(Value::String(u)) => Some((u.clone(), m.id)),
                    _ => None,
                })
                .collect(),
            ids: rows.iter().map(|m| m.id.0).collect(),
        })
    }

    fn resolve(&self, refs: &MediaRefs) -> BTreeSet<ObjectId> {
        refs.uuids
            .iter()
            .filter_map(|u| self.by_uuid.get(u).copied())
            .chain(
                refs.ids
                    .iter()
                    .filter(|id| self.ids.contains(id))
                    .map(|id| ObjectId(*id)),
            )
            .collect()
    }
}
