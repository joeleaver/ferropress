//! The form service's calls (module docs in `super`).

use std::collections::BTreeMap;

use ferropress_core::MEDIA_USAGE_TYPE;
use ferropress_core::error::CoreError;
use ferropress_core::form_usage;
use ferropress_core::forms::{
    FORM_DEFINITION_TYPE, FORM_TITLE_MAX, FORM_TYPE, LinkKind, Retention, definition_key,
    definition_of,
};
use ferropress_core::id_fence::delete_retiring_id_if;
use ferropress_core::media_usage::{
    self, HolderKind, MediaRefs, PENDING_PREFIX, WRITE_ATTEMPTS, row_key,
};
use ferropress_core::query::{Compare, Edge, FilterSpec};
use ferropress_core::store::RhypeStore;
use ferropress_core::txn::{Conflict, Guard, GuardValue, Transaction};
use ferropress_core::value::{FieldMap, Object, ObjectId, TypeName, Value};
use ferropress_core::{PAGE_TYPE, POST_TYPE};

use super::{FormError, FormInput, FormRecord, StoredDefinition};

type Result<T> = std::result::Result<T, FormError>;

fn form_type() -> TypeName {
    TypeName::from(FORM_TYPE)
}

/// The one row of `type_name` whose unique `field` is `value`.
async fn find_one(
    store: &dyn RhypeStore,
    type_name: &str,
    field: &str,
    value: &str,
) -> std::result::Result<Option<Object>, CoreError> {
    Ok(store
        .filter(FilterSpec {
            type_name: TypeName::from(type_name),
            field: field.to_owned(),
            op: Compare::Eq,
            value: Value::String(value.to_owned()),
            limit: Some(1),
        })
        .await?
        .into_iter()
        .next())
}

/// The form `uuid`.
pub async fn get_form(store: &dyn RhypeStore, uuid: &str) -> Result<FormRecord> {
    match find_one(store, FORM_TYPE, "uuid", uuid).await? {
        Some(row) => FormRecord::from_object(&row),
        None => Err(FormError::NotFound(uuid.to_owned())),
    }
}

/// Every form in the trash (`trashed`) or out of it, newest first.
pub async fn list_forms(store: &dyn RhypeStore, trashed: bool) -> Result<Vec<FormRecord>> {
    let mut forms = store
        .scan(&form_type())
        .await?
        .iter()
        .map(FormRecord::from_object)
        .collect::<Result<Vec<_>>>()?;
    forms.retain(|f| f.trashed_at.is_some() == trashed);
    forms.sort_by(|a, b| b.created_at.cmp(&a.created_at).then(b.id.cmp(&a.id)));
    Ok(forms)
}

/// Version `version` of form `uuid`'s definition.
pub async fn definition(
    store: &dyn RhypeStore,
    uuid: &str,
    version: u32,
) -> Result<StoredDefinition> {
    match find_one(
        store,
        FORM_DEFINITION_TYPE,
        "key",
        &definition_key(uuid, version),
    )
    .await?
    {
        Some(row) => StoredDefinition::from_object(&row),
        None => Err(FormError::NotFound(definition_key(uuid, version))),
    }
}

/// The definition submissions to form `uuid` are validated against now.
pub async fn latest_definition(store: &dyn RhypeStore, uuid: &str) -> Result<StoredDefinition> {
    let form = get_form(store, uuid).await?;
    definition(store, uuid, form.definition_version).await
}

/// The posts, pages and widgets that embed form `uuid`, by kind.
pub async fn embedded_in(
    store: &dyn RhypeStore,
    uuid: &str,
) -> Result<BTreeMap<HolderKind, Vec<ObjectId>>> {
    let form = get_form(store, uuid).await?;
    Ok(form_usage::holders_of(store, form.id).await?)
}

/// How many submissions form `uuid` holds (what a permanent delete takes with it).
pub async fn submission_count(store: &dyn RhypeStore, uuid: &str) -> Result<usize> {
    let form = get_form(store, uuid).await?;
    Ok(store
        .get_links(&Edge {
            type_name: form_type(),
            id: form.id,
            field: "submissions".to_owned(),
        })
        .await?
        .len())
}

/// Check what an author wrote, for a form with `action_count` actions.
async fn check_input(store: &dyn RhypeStore, input: &FormInput, action_count: usize) -> Result<()> {
    let title = input.title.trim();
    if title.is_empty() {
        return Err(FormError::Invalid("a form needs a title".to_owned()));
    }
    let chars = input.title.chars().count();
    if chars > FORM_TITLE_MAX {
        return Err(FormError::Invalid(format!(
            "the title is {chars} characters; the most is {FORM_TITLE_MAX}"
        )));
    }
    input.body.validate_form_body()?;
    input.settings.validate(action_count)?;
    if let Some(link) = input.settings.redirect_to {
        let (type_name, what) = match link.kind {
            LinkKind::Post => (POST_TYPE, "post"),
            LinkKind::Page => (PAGE_TYPE, "page"),
        };
        let gone = match store
            .get(&TypeName::from(type_name), ObjectId(link.id))
            .await
        {
            Ok(row) => matches!(row.get("deleted_at"), Some(Value::DateTime(_))),
            Err(CoreError::NotFound { .. }) => true,
            Err(e) => return Err(e.into()),
        };
        if gone {
            return Err(FormError::Invalid(format!(
                "form settings: redirect_to names no {what} #{}",
                link.id
            )));
        }
    }
    Ok(())
}

/// The fields an author's input sets on a `Form` row.
fn input_fields(input: &FormInput) -> Result<FieldMap> {
    Ok(FieldMap::from([
        (
            "title".to_owned(),
            Value::String(input.title.trim().to_owned()),
        ),
        (
            "status".to_owned(),
            Value::String(input.status.as_str().to_owned()),
        ),
        (
            "block_tree".to_owned(),
            Value::Json(input.body.to_json_value()?),
        ),
        (
            "settings".to_owned(),
            Value::Json(
                serde_json::to_value(&input.settings)
                    .map_err(|e| FormError::Store(CoreError::from(e)))?,
            ),
        ),
    ]))
}

/// The fields of a definition row for version `version` of form `uuid`.
fn definition_fields(uuid: &str, version: u32, input: &FormInput, now: i64) -> Result<FieldMap> {
    let fields = serde_json::to_value(definition_of(&input.body))
        .map_err(|e| FormError::Store(CoreError::from(e)))?;
    Ok(FieldMap::from([
        (
            "key".to_owned(),
            Value::String(definition_key(uuid, version)),
        ),
        ("version".to_owned(), Value::U32(version)),
        ("fields".to_owned(), Value::Json(fields)),
        ("created_at".to_owned(), Value::DateTime(now)),
    ]))
}

/// The media a form body adds over `before`, resolved: the items to list, or the refs
/// that name nothing (`MissingMedia`).
async fn resolve_media(
    store: &dyn RhypeStore,
    row: &FieldMap,
    before: Option<&FieldMap>,
) -> Result<std::collections::BTreeSet<ObjectId>> {
    let refs = MediaRefs::of_content(row);
    let resolved = media_usage::resolve(store, &refs).await?;
    let added_missing = match before {
        Some(before) => resolved.missing.added_since(&MediaRefs::of_content(before)),
        None => resolved.missing,
    };
    if added_missing.is_empty() {
        Ok(resolved.media)
    } else {
        Err(FormError::MissingMedia(added_missing))
    }
}

/// Create a form from `input` at `now` (epoch milliseconds), with no actions, its
/// definition at version 1, rev 1, and the media set of its body.
pub async fn create_form(store: &dyn RhypeStore, input: FormInput, now: i64) -> Result<FormRecord> {
    check_input(store, &input, 0).await?;
    let uuid = uuid::Uuid::now_v7().to_string();
    let mut fields = input_fields(&input)?;
    fields.extend([
        ("uuid".to_owned(), Value::String(uuid.clone())),
        ("actions".to_owned(), Value::Json(serde_json::json!([]))),
        ("definition_version".to_owned(), Value::U32(1)),
        ("rev".to_owned(), Value::U64(1)),
        ("created_at".to_owned(), Value::DateTime(now)),
        ("updated_at".to_owned(), Value::DateTime(now)),
        ("meta".to_owned(), Value::Json(serde_json::json!({}))),
    ]);
    let definition = definition_fields(&uuid, 1, &input, now)?;
    let mut last = None;
    for _ in 0..WRITE_ATTEMPTS {
        let media = resolve_media(store, &fields, None).await?;
        let mut txn = Transaction::new();
        let form = txn.create_row(FORM_TYPE, fields.clone());
        let def = txn.create_row(FORM_DEFINITION_TYPE, definition.clone());
        txn.link(FORM_DEFINITION_TYPE, def, "form", form);
        // The media set starts under a pending key, as a new post's does: the form's id
        // isn't known until the commit.
        let pending = format!("{PENDING_PREFIX}{}", uuid::Uuid::new_v4());
        media_usage::stage_replace(&mut txn, HolderKind::Form, &pending, form, None, &media);
        match store.transaction(txn).await {
            Ok(done) => {
                let id = done.created[0];
                let key = row_key(HolderKind::Form, id);
                media_usage::finish_pending(
                    store,
                    MEDIA_USAGE_TYPE,
                    done.created[2],
                    &pending,
                    &key,
                )
                .await;
                return get_form(store, &uuid).await;
            }
            // Media deleted since it was resolved: resolve again.
            Err(e) if media_usage::lost_race(&e) => last = Some(e),
            Err(e) => return Err(e.into()),
        }
    }
    Err(FormError::Store(
        last.unwrap_or(CoreError::Conflict(Conflict::Guard { op: 0 })),
    ))
}

/// Copy form `uuid` as a new form: a new uuid, its body, settings and status, no
/// submissions and **no actions** (they send personal data somewhere, so an
/// Administrator adds them to the copy deliberately). Titled `title`, or the original's
/// with " (copy)". The copy is validated again like any new form, never trusted.
///
/// A retention of `until_delivered` needs actions to wait for, and the copy has none, so
/// the copy keeps submissions for the default number of days instead.
pub async fn duplicate_form(
    store: &dyn RhypeStore,
    uuid: &str,
    title: Option<String>,
    now: i64,
) -> Result<FormRecord> {
    let original = get_form(store, uuid).await?;
    let title = title.unwrap_or_else(|| {
        let suffix = " (copy)";
        let keep = FORM_TITLE_MAX - suffix.chars().count();
        let base: String = original.title.chars().take(keep).collect();
        format!("{base}{suffix}")
    });
    let mut settings = original.settings;
    if settings.retention == Retention::UntilDelivered {
        settings.retention = Retention::default();
    }
    let input = FormInput {
        title,
        status: original.status,
        body: original.body,
        settings,
    };
    create_form(store, input, now).await
}

/// Save `input` over form `uuid`, which the caller read at `expected_rev`. A change to
/// its fields writes the next definition version, and the form's media set is replaced,
/// in the same transaction. Refused when the form was saved since (`Stale`) or is in the
/// trash.
pub async fn save_form(
    store: &dyn RhypeStore,
    uuid: &str,
    expected_rev: u64,
    input: FormInput,
    now: i64,
) -> Result<FormRecord> {
    let mut last = None;
    for _ in 0..WRITE_ATTEMPTS {
        // The media set before the row (`media_usage` module docs): a set replaced after
        // this read fails the commit's guard, and the loop reads both again.
        let current = get_form(store, uuid).await?;
        let key = row_key(HolderKind::Form, current.id);
        let set = media_usage::current_set(store, &key).await?;
        let current = get_form(store, uuid).await?;
        if current.rev != expected_rev {
            return Err(FormError::Stale {
                expected: expected_rev,
                current: current.rev,
            });
        }
        if current.trashed_at.is_some() {
            return Err(FormError::Trashed);
        }
        check_input(store, &input, current.action_count()).await?;

        let latest = definition(store, uuid, current.definition_version).await?;
        let fields_changed = latest.fields != definition_of(&input.body);
        let version = if fields_changed {
            current.definition_version + 1
        } else {
            current.definition_version
        };
        let before = FieldMap::from([(
            "block_tree".to_owned(),
            Value::Json(current.body.to_json_value()?),
        )]);
        let mut patch = input_fields(&input)?;
        let media = resolve_media(store, &patch, Some(&before)).await?;

        patch.extend([
            ("definition_version".to_owned(), Value::U32(version)),
            ("rev".to_owned(), Value::U64(current.rev + 1)),
            ("updated_at".to_owned(), Value::DateTime(now)),
        ]);
        let mut txn = Transaction::new();
        txn.update_if(FORM_TYPE, current.id, patch, rev_guard(current.rev));
        media_usage::stage_replace(
            &mut txn,
            HolderKind::Form,
            &key,
            current.id.into(),
            set,
            &media,
        );
        if fields_changed {
            let def = txn.create_row(
                FORM_DEFINITION_TYPE,
                definition_fields(uuid, version, &input, now)?,
            );
            txn.link(FORM_DEFINITION_TYPE, def, "form", current.id);
        }
        match store.transaction(txn).await {
            Ok(_) => return get_form(store, uuid).await,
            // Lost a race: a save that committed first shows as a new rev on the next
            // read (`Stale`); a replaced media set or deleted media is read again.
            Err(e) if media_usage::lost_race(&e) => last = Some(e),
            Err(e) => return Err(e.into()),
        }
    }
    Err(FormError::Store(
        last.unwrap_or(CoreError::Conflict(Conflict::Guard { op: 0 })),
    ))
}

fn rev_guard(rev: u64) -> Guard {
    Guard::field_eq("rev", GuardValue::U64(rev))
}

/// Commit a transaction guarded on form `uuid`'s rev: a conflict (a save that committed
/// first, or a definition version it took) is answered `Stale` with the rev now stored.
async fn commit_guarded(
    store: &dyn RhypeStore,
    uuid: &str,
    expected_rev: u64,
    txn: Transaction,
) -> Result<()> {
    match store.transaction(txn).await {
        Ok(_) => Ok(()),
        Err(CoreError::Conflict(_)) => Err(FormError::Stale {
            expected: expected_rev,
            current: get_form(store, uuid).await?.rev,
        }),
        Err(e) => Err(e.into()),
    }
}

/// Move form `uuid` to or from the trash, guarded on its rev. Already where it is asked
/// to go: answered as it is.
async fn set_trashed(
    store: &dyn RhypeStore,
    uuid: &str,
    trashed_at: Option<i64>,
    now: i64,
) -> Result<FormRecord> {
    let current = get_form(store, uuid).await?;
    if current.trashed_at.is_some() == trashed_at.is_some() {
        return Ok(current);
    }
    let patch = FieldMap::from([
        (
            "trashed_at".to_owned(),
            trashed_at.map_or(Value::Null, Value::DateTime),
        ),
        ("rev".to_owned(), Value::U64(current.rev + 1)),
        ("updated_at".to_owned(), Value::DateTime(now)),
    ]);
    let mut txn = Transaction::new();
    txn.update_if(FORM_TYPE, current.id, patch, rev_guard(current.rev));
    commit_guarded(store, uuid, current.rev, txn).await?;
    get_form(store, uuid).await
}

/// Put form `uuid` in the trash at `now`. Its embeds render nothing and intake answers
/// 404 while it is there; it keeps its status, submissions and actions.
pub async fn trash_form(store: &dyn RhypeStore, uuid: &str, now: i64) -> Result<FormRecord> {
    set_trashed(store, uuid, Some(now), now).await
}

/// Bring form `uuid` back from the trash, open or closed as it was. Its body passed the
/// form rules when saved, and those limits never go down, so it still passes.
pub async fn restore_form(store: &dyn RhypeStore, uuid: &str, now: i64) -> Result<FormRecord> {
    set_trashed(store, uuid, None, now).await
}

/// Delete form `uuid` for good, with its definitions, submissions and deliveries. Only
/// from the trash, and refused while anything embeds it (`Embedded`, naming what does).
pub async fn delete_form(store: &dyn RhypeStore, uuid: &str) -> Result<()> {
    let form = get_form(store, uuid).await?;
    if form.trashed_at.is_none() {
        return Err(FormError::NotTrashed);
    }
    let holders = form_usage::holders_of(store, form.id).await?;
    if !holders.is_empty() {
        return Err(FormError::Embedded(describe_holders(&holders)));
    }
    // Guarded on the rev read above: a restore (or any write) since then fails the delete.
    match delete_retiring_id_if(store, &form_type(), form.id, rev_guard(form.rev)).await {
        Ok(()) => Ok(()),
        // Embedded since the check above: the store's `deny` decided it.
        Err(CoreError::DeleteDenied { .. }) => Err(FormError::Embedded(describe_holders(
            &form_usage::holders_of(store, form.id).await?,
        ))),
        Err(CoreError::Conflict(_)) => Err(FormError::Stale {
            expected: form.rev,
            current: get_form(store, uuid).await?.rev,
        }),
        Err(e) => Err(e.into()),
    }
}

/// `post #3, post #9, page #2`.
fn describe_holders(holders: &BTreeMap<HolderKind, Vec<ObjectId>>) -> String {
    let named: Vec<String> = holders
        .iter()
        .flat_map(|(kind, ids)| {
            ids.iter()
                .map(move |id| format!("{} #{}", kind.field(), id.0))
        })
        .collect();
    if named.is_empty() {
        "a post, page or widget".to_owned()
    } else {
        named.join(", ")
    }
}
