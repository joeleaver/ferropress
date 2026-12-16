//! Shared `Setting`-table access for the admin's config surfaces (site settings and
//! plugin config). Both persist typed JSON values into the key/value `Setting`
//! singleton (`key @unique`, `value: String` holding JSON), so the read-one and
//! upsert logic lives here once rather than being duplicated per surface.

use std::collections::HashMap;

use serde_json::Value as JsonValue;

use ferropress_core::SETTING_TYPE;
use ferropress_core::error::CoreError;
use ferropress_core::media_usage::{HolderKind, current_set, resolve, setting_key, stage_replace};
use ferropress_core::query::{Compare, FilterSpec};
use ferropress_core::txn::{RowRef, Transaction};
use ferropress_core::value::{FieldMap, Object, ObjectId, TypeName, Value};
use ferropress_serve::themes::stored::{ACTIVE_THEME_KEY, StoredThemes};

use super::AdminError;
use super::media_holders::MediaFields;
use super::themes::service::refusal;
use crate::AppState;

/// Fetch the `Setting` row for `key` (`@unique`, so at most one). There is no
/// get-by-key store verb; filter on the indexed key and take the first.
pub(crate) async fn load_setting(
    state: &AppState,
    key: &str,
) -> Result<Option<Object>, AdminError> {
    Ok(state
        .store
        .filter(FilterSpec {
            type_name: TypeName::from(SETTING_TYPE),
            field: "key".to_owned(),
            op: Compare::Eq,
            value: Value::String(key.to_owned()),
            limit: Some(1),
        })
        .await?
        .into_iter()
        .next())
}

/// Write one setting: update the existing row, or create it. `value` is stored as a
/// JSON-encoded String (the SDL column is `String`, not `Json`); `autoload` is set
/// true. A create is only reached when no row exists; `key` is `@unique`, so a
/// concurrent double-create of the SAME absent key would collide — acceptable for the
/// single-admin surface (a lost concurrent write is recovered by re-saving), and the
/// common path is update. Never for a setting that holds media: it keeps no usage set,
/// so those go through [`save_settings`] (theme settings, its one caller, hold none).
pub(crate) async fn upsert_setting(
    state: &AppState,
    key: &str,
    value: &JsonValue,
) -> Result<(), AdminError> {
    let encoded = serde_json::to_string(value)
        .map_err(|_| AdminError::BadRequest(format!("value for {key:?} is not serializable")))?;

    match load_setting(state, key).await? {
        Some(existing) => {
            let mut patch: FieldMap = HashMap::new();
            patch.insert("value".to_owned(), Value::String(encoded));
            state
                .store
                .update(&TypeName::from(SETTING_TYPE), existing.id, patch)
                .await?;
        }
        None => {
            let mut fields: FieldMap = HashMap::new();
            fields.insert("key".to_owned(), Value::String(key.to_owned()));
            fields.insert("value".to_owned(), Value::String(encoded));
            fields.insert("autoload".to_owned(), Value::Bool(true));
            let _: ObjectId = state
                .store
                .create(&TypeName::from(SETTING_TYPE), fields)
                .await?;
        }
    }
    Ok(())
}

/// Stage into `txn` the write of one setting: an update of `existing` (the key's row), or a
/// create when there is none. `value` is stored JSON-encoded, as [`upsert_setting`] stores
/// it. A create racing another writer's create of the same key fails the transaction with
/// a `Conflict` (the key is `@unique`), for the caller to read again. Answers the row
/// written, and the fields it holds once the write commits.
fn stage_setting(
    txn: &mut Transaction,
    existing: Option<&Object>,
    key: &str,
    value: &JsonValue,
) -> Result<(RowRef, FieldMap), AdminError> {
    let encoded = serde_json::to_string(value)
        .map_err(|_| AdminError::BadRequest(format!("value for {key:?} is not serializable")))?;
    let fields: FieldMap = HashMap::from([
        ("key".to_owned(), Value::String(key.to_owned())),
        ("value".to_owned(), Value::String(encoded.clone())),
    ]);
    let row = match existing {
        Some(row) => {
            txn.update(
                SETTING_TYPE,
                row.id,
                HashMap::from([("value".to_owned(), Value::String(encoded))]),
            );
            RowRef::Existing(row.id)
        }
        None => {
            let mut create = fields.clone();
            create.insert("autoload".to_owned(), Value::Bool(true));
            txn.create_row(SETTING_TYPE, create)
        }
    };
    Ok((row, fields))
}

/// How many times a save reads again and retries after another write moved what it was
/// guarded on (another save, a delete of the theme it makes the site's, or of media it
/// picks) before answering `conflict`.
const SAVE_ATTEMPTS: usize = 8;

/// Store `entries` (validated `(key, value)` pairs, keys as stored) in one transaction: a
/// key whose stored value already equals its new one is left alone, and so is a key with
/// no row whose new value is its default in `defaults` (keys as stored): a form sends
/// every field, and a field left at its default was not chosen, so it stays unset
/// (readers fall back to the default either way, and a default applied later, such as
/// Typography turned on for a site imported from WordPress, still applies). Any other is
/// updated or created. A setting that holds a media id replaces its media usage set in the same
/// transaction (`media_holders`), and a value naming media that does not exist (but did
/// not already) is refused with `400` on `request_field(key)`. A theme made the site's is
/// guarded against being deleted meanwhile, and refused with `400` on `appearance.theme`
/// when it is. A transaction that lost a race is read again and retried. Nothing is
/// written unless the whole save is.
pub(crate) async fn save_settings(
    state: &AppState,
    entries: &[(String, JsonValue)],
    defaults: &serde_json::Map<String, JsonValue>,
    request_field: impl Fn(&str) -> String,
) -> Result<(), AdminError> {
    let store = state.store.as_ref();
    let themes = StoredThemes::new(state.store.clone(), state.blobs.clone());
    let media = MediaFields::of(state);
    for _ in 0..SAVE_ATTEMPTS {
        // Usage sets before the rows they describe (`ferropress_core::media_usage`).
        let mut sets = HashMap::new();
        for (key, _) in entries {
            if media.is_media_setting(key) {
                sets.insert(key.as_str(), current_set(store, &setting_key(key)).await?);
            }
        }
        let rows: HashMap<String, Object> = store
            .scan(&TypeName::from(SETTING_TYPE))
            .await?
            .into_iter()
            .filter_map(|row| match row.get("key") {
                Some(Value::String(key)) => Some((key.clone(), row)),
                _ => None,
            })
            .collect();
        let mut txn = Transaction::new();
        for (key, value) in entries {
            let row = rows.get(key);
            let unchanged = match row {
                Some(row) => stored_value(row).as_ref() == Some(value),
                None => defaults.get(key) == Some(value),
            };
            if unchanged {
                continue;
            }
            let (holder, fields) = stage_setting(&mut txn, row, key, value)?;
            if let Some(current) = sets.get(key.as_str()) {
                let before = row
                    .map(|r| media.refs(HolderKind::Setting, &r.fields))
                    .unwrap_or_default();
                let resolved = resolve(store, &media.refs(HolderKind::Setting, &fields)).await?;
                let missing = resolved.missing.added_since(&before);
                if !missing.is_empty() {
                    return Err(AdminError::BadRequest(format!(
                        "no such media: {}",
                        missing.describe()
                    ))
                    .on_field(request_field(key)));
                }
                stage_replace(
                    &mut txn,
                    HolderKind::Setting,
                    &setting_key(key),
                    holder,
                    *current,
                    &resolved.media,
                );
            }
            if key == ACTIVE_THEME_KEY
                && let Some(theme) = value.as_str()
            {
                themes
                    .guard_activation(theme, &mut txn)
                    .await
                    .map_err(refusal)?;
            }
        }
        if txn.is_empty() {
            return Ok(());
        }
        match store.transaction(txn).await {
            Ok(_) => return Ok(()),
            // Another writer moved a guarded row, created a key first, removed a row this
            // save updates, or deleted media it links: read again.
            Err(CoreError::Conflict(_) | CoreError::NotFound { .. }) => continue,
            Err(e) => return Err(e.into()),
        }
    }
    Err(AdminError::Conflict(
        "the settings kept changing while they were being saved; try again".to_owned(),
    ))
}

/// A `Setting` row's value, parsed (`None` when it does not parse).
fn stored_value(row: &Object) -> Option<JsonValue> {
    match row.get("value") {
        Some(Value::String(raw)) => serde_json::from_str(raw).ok(),
        _ => None,
    }
}

/// Remove the setting `key`, so readers fall back to its default. A key with no row is
/// already removed: `Ok`.
pub(crate) async fn delete_setting(state: &AppState, key: &str) -> Result<(), AdminError> {
    if let Some(existing) = load_setting(state, key).await? {
        state
            .store
            .delete(&TypeName::from(SETTING_TYPE), existing.id)
            .await?;
    }
    Ok(())
}
