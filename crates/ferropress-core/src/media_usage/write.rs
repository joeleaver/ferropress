//! Writing a holder together with its usage set (the module docs' "The write").

use std::collections::BTreeSet;

use crate::error::{CoreError, Result};
use crate::form_usage::{self, FormRefs};
use crate::forms::FORM_TYPE;
use crate::query::{Compare, FilterSpec};
use crate::store::RhypeStore;
use crate::txn::{Conflict, Guard, GuardValue, RowRef, Transaction};
use crate::value::{FieldMap, ObjectId, TypeName, Value};
use crate::{MEDIA_TYPE, MEDIA_USAGE_TYPE};

use super::refs::{MediaRefs, resolve};
use super::{HolderKind, PENDING_PREFIX, row_key, setting_key};

/// How many times a write is read again and retried after losing a race before it gives
/// up with the last [`CoreError::Conflict`].
pub const WRITE_ATTEMPTS: usize = 8;

/// Why a holder write failed.
#[derive(Debug)]
pub enum UsageError {
    /// The write adds references to media that does not exist (deleted, perhaps, while
    /// the write was being made). Nothing was written.
    Missing(MediaRefs),
    /// The write adds embeds of forms that do not exist or are in the trash (uuids).
    /// Nothing was written.
    MissingForms(FormRefs),
    /// The store failed, or the write kept losing races ([`CoreError::Conflict`]).
    Store(CoreError),
}

impl From<CoreError> for UsageError {
    fn from(e: CoreError) -> Self {
        UsageError::Store(e)
    }
}

/// The usage set stored under `key`, if any. Read it BEFORE the holder row it describes
/// (module docs).
pub async fn current_set(store: &dyn RhypeStore, key: &str) -> Result<Option<ObjectId>> {
    Ok(store
        .filter(FilterSpec {
            type_name: TypeName::from(MEDIA_USAGE_TYPE),
            field: "holder".to_owned(),
            op: Compare::Eq,
            value: Value::String(key.to_owned()),
            limit: Some(1),
        })
        .await?
        .into_iter()
        .next()
        .map(|row| row.id))
}

/// Stage into `txn` the replacement of a holder's usage set: delete `current` (guarded on
/// still being the set under `key`, so a write that replaced it meanwhile fails this
/// transaction), then create a set under `key`, linked to the holder row `holder` and to
/// every item of `media`. The created set is the transaction's next create.
pub fn stage_replace(
    txn: &mut Transaction,
    kind: HolderKind,
    key: &str,
    holder: RowRef,
    current: Option<ObjectId>,
    media: &BTreeSet<ObjectId>,
) {
    if let Some(set) = current {
        txn.delete_if(
            MEDIA_USAGE_TYPE,
            set,
            Guard::field_eq("holder", GuardValue::String(key.to_owned())),
        );
    }
    let set = txn.create_row(
        MEDIA_USAGE_TYPE,
        FieldMap::from([("holder".to_owned(), Value::String(key.to_owned()))]),
    );
    txn.link(MEDIA_USAGE_TYPE, set, kind.field(), holder);
    for id in media {
        txn.link(MEDIA_USAGE_TYPE, set, "media", *id);
    }
}

/// Whether a transaction that staged a usage replacement lost a race and should be built
/// again from fresh reads: a guard or `@unique` conflict (another write replaced the set,
/// or created it first), or a link to media (or a form) deleted since it was resolved.
pub fn lost_race(e: &CoreError) -> bool {
    match e {
        CoreError::Conflict(_) => true,
        CoreError::NotFound { type_name, .. } => type_name == MEDIA_TYPE || type_name == FORM_TYPE,
        _ => false,
    }
}

/// The usage-set key of a holder row whose fields are `fields`: a setting by its `key`,
/// anything else by its id.
pub(super) fn key_of(kind: HolderKind, id: ObjectId, fields: &FieldMap) -> String {
    match (kind, fields.get("key")) {
        (HolderKind::Setting, Some(Value::String(key))) => setting_key(key),
        _ => row_key(kind, id),
    }
}

/// Patch holder row `id` and replace its usage set, in one transaction, read again and
/// retried while it loses races. `refs_of` gives the references a row with these fields
/// holds; the new set is built from the row as the patch leaves it, and a reference the
/// row did not hold before must name existing media ([`UsageError::Missing`]).
pub async fn update_holder(
    store: &dyn RhypeStore,
    kind: HolderKind,
    id: ObjectId,
    patch: FieldMap,
    refs_of: impl Fn(&FieldMap) -> MediaRefs,
) -> std::result::Result<(), UsageError> {
    let type_name = TypeName::from(kind.type_name());
    let mut last = None;
    for _ in 0..WRITE_ATTEMPTS {
        // The set first, then the row: a write that lands between the two replaced the set
        // this one deletes, so this one fails and reads again.
        let current = match kind {
            // A setting's key is in its row; read the row once to learn it, then read the
            // set, then the row again.
            HolderKind::Setting => {
                let row = store.get(&type_name, id).await?;
                current_set(store, &key_of(kind, id, &row.fields)).await?
            }
            _ => current_set(store, &row_key(kind, id)).await?,
        };
        // A write that can't change the forms the row embeds leaves its form set alone.
        let forms_set = if form_usage::holds_forms(kind) && form_usage::patch_touches(kind, &patch)
        {
            Some(form_usage::current_set(store, &row_key(kind, id)).await?)
        } else {
            None
        };
        let row = store.get(&type_name, id).await?;
        let key = key_of(kind, id, &row.fields);
        let before = refs_of(&row.fields);
        let forms_before = form_usage::refs_of(kind, &row.fields);
        let mut after_fields = row.fields;
        after_fields.extend(patch.clone());
        let resolved = resolve(store, &refs_of(&after_fields)).await?;
        let added_missing = resolved.missing.added_since(&before);
        if !added_missing.is_empty() {
            return Err(UsageError::Missing(added_missing));
        }

        let mut txn = Transaction::new();
        txn.update(kind.type_name(), id, patch.clone());
        stage_replace(
            &mut txn,
            kind,
            &key,
            RowRef::Existing(id),
            current,
            &resolved.media,
        );
        if let Some(forms_current) = forms_set {
            let forms_after = form_usage::refs_of(kind, &after_fields);
            let forms = form_usage::resolve(store, &forms_after).await?;
            let added: FormRefs = forms
                .unavailable
                .difference(&forms_before)
                .cloned()
                .collect();
            if !added.is_empty() {
                return Err(UsageError::MissingForms(added));
            }
            form_usage::stage_replace(
                &mut txn,
                kind,
                &row_key(kind, id),
                RowRef::Existing(id),
                forms_current,
                &forms.forms,
            );
        }
        match store.transaction(txn).await {
            Ok(_) => return Ok(()),
            Err(e) if lost_race(&e) => last = Some(e),
            Err(e) => return Err(e.into()),
        }
    }
    Err(UsageError::Store(
        last.unwrap_or(CoreError::Conflict(Conflict::Guard { op: 0 })),
    ))
}

/// Create a holder row with `fields` and, when it uses media, its usage set, in one
/// transaction (retried while a link loses to a media delete). Every reference must name
/// existing media ([`UsageError::Missing`]). A post, page or widget's set is created under
/// a pending key and renamed once the id is known (module docs).
pub async fn create_holder(
    store: &dyn RhypeStore,
    kind: HolderKind,
    fields: FieldMap,
    refs_of: impl Fn(&FieldMap) -> MediaRefs,
) -> std::result::Result<ObjectId, UsageError> {
    let type_name = TypeName::from(kind.type_name());
    let refs = refs_of(&fields);
    let form_refs = form_usage::refs_of(kind, &fields);
    let mut last = None;
    for _ in 0..WRITE_ATTEMPTS {
        let resolved = resolve(store, &refs).await?;
        if !resolved.missing.is_empty() {
            return Err(UsageError::Missing(resolved.missing));
        }
        let forms = form_usage::resolve(store, &form_refs).await?;
        if !forms.unavailable.is_empty() {
            return Err(UsageError::MissingForms(forms.unavailable));
        }
        if resolved.media.is_empty() && forms.forms.is_empty() && kind != HolderKind::Setting {
            // Nothing to protect, and a holder with no usage set uses nothing.
            return Ok(store.create(&type_name, fields).await?);
        }
        let (key, pending) = match (kind, fields.get("key")) {
            (HolderKind::Setting, Some(Value::String(k))) => (setting_key(k), false),
            _ => (format!("{PENDING_PREFIX}{}", uuid::Uuid::new_v4()), true),
        };
        // A setting's set is keyed by the setting's key, so a set left under that key is
        // replaced (deleting a setting row cascades to its set, so there should be none). A
        // concurrent create of the same key fails this transaction on the `@unique` keys.
        let current = if pending {
            None
        } else {
            current_set(store, &key).await?
        };
        let mut txn = Transaction::new();
        let holder = txn.create_row(kind.type_name(), fields.clone());
        stage_replace(&mut txn, kind, &key, holder, current, &resolved.media);
        // A new holder has no form set yet; one it needs starts pending like its media
        // set (a setting never embeds forms, so this key is always a pending one).
        let forms_key = format!("{PENDING_PREFIX}{}", uuid::Uuid::new_v4());
        let forms_staged = form_usage::holds_forms(kind)
            && form_usage::stage_replace(&mut txn, kind, &forms_key, holder, None, &forms.forms);
        match store.transaction(txn).await {
            Ok(done) => {
                let id = done.created[0];
                if pending {
                    finish_pending(
                        store,
                        MEDIA_USAGE_TYPE,
                        done.created[1],
                        &key,
                        &row_key(kind, id),
                    )
                    .await;
                }
                if forms_staged {
                    finish_pending(
                        store,
                        form_usage::FORM_USAGE_TYPE,
                        done.created[2],
                        &forms_key,
                        &row_key(kind, id),
                    )
                    .await;
                }
                return Ok(id);
            }
            Err(e) if lost_race(&e) => last = Some(e),
            Err(e) => return Err(e.into()),
        }
    }
    Err(UsageError::Store(
        last.unwrap_or(CoreError::Conflict(Conflict::Guard { op: 0 })),
    ))
}

/// Give the usage set `set` (a `usage_type` row: a media or a form set), created under the
/// pending key `pending`, its holder's key
/// `key`. If another write already created a set under `key` (it learnt the new id and
/// saved the holder first, from the holder as it now is), that set is the current one and
/// this one is deleted. A failure is logged, not answered: the holder was written and its
/// media is protected either way, and [`super::reconcile_all`] settles the set at the next
/// boot.
pub(super) async fn finish_pending(
    store: &dyn RhypeStore,
    usage_type: &str,
    set: ObjectId,
    pending: &str,
    key: &str,
) {
    let still_pending = || Guard::field_eq("holder", GuardValue::String(pending.to_owned()));
    let mut rename = Transaction::new();
    rename.update_if(
        usage_type,
        set,
        FieldMap::from([("holder".to_owned(), Value::String(key.to_owned()))]),
        still_pending(),
    );
    let outcome = match store.transaction(rename).await {
        Err(CoreError::Conflict(Conflict::Unique { .. })) => {
            let mut drop = Transaction::new();
            drop.delete_if(usage_type, set, still_pending());
            store.transaction(drop).await.map(|_| ())
        }
        other => other.map(|_| ()),
    };
    match outcome {
        // Gone or renamed already: a boot reconcile settled it.
        Ok(()) | Err(CoreError::Conflict(Conflict::Guard { .. })) => {}
        Err(e) => tracing::warn!(
            error = %e,
            set = set.0,
            key,
            usage_type,
            "a new holder's usage set kept its pending key; the next boot settles it"
        ),
    }
}

/// The media a usage set lists.
pub(super) async fn set_media(store: &dyn RhypeStore, set: ObjectId) -> Result<BTreeSet<ObjectId>> {
    Ok(store
        .get_links(&crate::query::Edge {
            type_name: TypeName::from(MEDIA_USAGE_TYPE),
            id: set,
            field: "media".to_owned(),
        })
        .await?
        .into_iter()
        .map(|(id, _)| id)
        .collect())
}
