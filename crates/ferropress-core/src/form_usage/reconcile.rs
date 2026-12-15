//! Bringing form sets in line with their holders: a set a crash left under a pending key,
//! and any set that lists other forms than its holder embeds (module docs).

use std::collections::{BTreeSet, HashMap};

use crate::error::{CoreError, Result};
use crate::forms::FORM_TYPE;
use crate::media_usage::{PENDING_PREFIX, WRITE_ATTEMPTS, lost_race, row_key};
use crate::store::RhypeStore;
use crate::txn::{Conflict, Guard, GuardValue, RowRef, Transaction};
use crate::value::{ObjectId, TypeName, Value};

use super::{FORM_HOLDER_KINDS, FORM_USAGE_TYPE, current_set, holder_of, refs_of, stage_replace};
use crate::media_usage::HolderKind;

/// Make holder `id`'s form set list exactly the existing forms its row embeds now, without
/// changing the row. Answers whether it wrote. A holder that is gone is left alone: its
/// set went with it.
async fn reconcile(store: &dyn RhypeStore, kind: HolderKind, id: ObjectId) -> Result<bool> {
    let key = row_key(kind, id);
    let mut last = None;
    for _ in 0..WRITE_ATTEMPTS {
        let current = current_set(store, &key).await?;
        let row = match store.get(&TypeName::from(kind.type_name()), id).await {
            Ok(row) => row,
            Err(CoreError::NotFound { .. }) => return Ok(false),
            Err(e) => return Err(e),
        };
        let forms = super::resolve(store, &refs_of(kind, &row.fields))
            .await?
            .forms;
        let listed = match current {
            Some(set) => set_forms(store, set).await?,
            None => BTreeSet::new(),
        };
        if listed == forms && (current.is_some() || forms.is_empty()) {
            return Ok(false);
        }
        let mut txn = Transaction::new();
        stage_replace(&mut txn, kind, &key, RowRef::Existing(id), current, &forms);
        match store.transaction(txn).await {
            Ok(_) => return Ok(true),
            Err(e) if lost_race(&e) => last = Some(e),
            Err(e) => return Err(e),
        }
    }
    Err(last.unwrap_or(CoreError::Conflict(Conflict::Guard { op: 0 })))
}

/// The forms a form set lists.
async fn set_forms(store: &dyn RhypeStore, set: ObjectId) -> Result<BTreeSet<ObjectId>> {
    Ok(store
        .get_links(&crate::query::Edge {
            type_name: TypeName::from(FORM_USAGE_TYPE),
            id: set,
            field: "forms".to_owned(),
        })
        .await?
        .into_iter()
        .map(|(id, _)| id)
        .collect())
}

/// Reconcile every holder that embeds a form or has a form set, then remove the sets left
/// under a pending key (each guarded on still being pending: the write that made it may
/// rename it meanwhile). Run once at boot. Answers how many sets were written or removed.
/// Reads are batched (one scan per type); only a holder whose set differs is reconciled
/// one by one, so a run over an index already in line writes nothing.
pub async fn reconcile_all(store: &dyn RhypeStore) -> Result<usize> {
    let usage = TypeName::from(FORM_USAGE_TYPE);
    let sets = store.scan(&usage).await?;
    let set_ids: Vec<ObjectId> = sets.iter().map(|s| s.id).collect();
    let listed: HashMap<String, BTreeSet<ObjectId>> = sets
        .iter()
        .zip(store.get_links_many(&usage, &set_ids, "forms").await?)
        .filter_map(|(set, forms)| match set.get("holder") {
            Some(Value::String(key)) => Some((key.clone(), forms.into_iter().collect())),
            _ => None,
        })
        .collect();
    let forms_by_uuid: HashMap<String, ObjectId> = store
        .scan(&TypeName::from(FORM_TYPE))
        .await?
        .into_iter()
        .filter_map(|f| match f.get("uuid") {
            Some(Value::String(u)) => Some((u.clone(), f.id)),
            _ => None,
        })
        .collect();

    let mut written = 0;
    for kind in FORM_HOLDER_KINDS {
        for row in store.scan(&TypeName::from(kind.type_name())).await? {
            let forms: BTreeSet<ObjectId> = refs_of(kind, &row.fields)
                .iter()
                .filter_map(|u| forms_by_uuid.get(u).copied())
                .collect();
            let in_line = match listed.get(&row_key(kind, row.id)) {
                Some(set) => *set == forms,
                None => forms.is_empty(),
            };
            if !in_line && reconcile(store, kind, row.id).await? {
                written += 1;
            }
        }
    }

    for set in &sets {
        let Some(Value::String(key)) = set.get("holder") else {
            continue;
        };
        if !key.starts_with(PENDING_PREFIX) {
            continue;
        }
        // Its holder's own set was made right above (or now, if the holder was created
        // after the scan); the pending one only duplicates it.
        if let Some((kind, holder)) = holder_of(store, set.id).await?
            && reconcile(store, kind, holder).await?
        {
            written += 1;
        }
        let mut drop = Transaction::new();
        drop.delete_if(
            FORM_USAGE_TYPE,
            set.id,
            Guard::field_eq("holder", GuardValue::String(key.clone())),
        );
        match store.transaction(drop).await {
            Ok(_) => written += 1,
            Err(CoreError::Conflict(_)) => {}
            Err(e) => return Err(e),
        }
    }
    Ok(written)
}
