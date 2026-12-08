//! Shared `Setting`-table access for the admin's config surfaces (site settings and
//! plugin config). Both persist typed JSON values into the key/value `Setting`
//! singleton (`key @unique`, `value: String` holding JSON), so the read-one and
//! upsert logic lives here once rather than being duplicated per surface.

use std::collections::HashMap;

use serde_json::Value as JsonValue;

use ferropress_core::SETTING_TYPE;
use ferropress_core::query::{Compare, FilterSpec};
use ferropress_core::txn::Transaction;
use ferropress_core::value::{FieldMap, Object, ObjectId, TypeName, Value};

use super::AdminError;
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
/// common path is update.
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
/// a `Conflict` (the key is `@unique`), for the caller to read again.
pub(crate) fn stage_setting(
    txn: &mut Transaction,
    existing: Option<&Object>,
    key: &str,
    value: &JsonValue,
) -> Result<(), AdminError> {
    let encoded = serde_json::to_string(value)
        .map_err(|_| AdminError::BadRequest(format!("value for {key:?} is not serializable")))?;
    match existing {
        Some(row) => {
            txn.update(
                SETTING_TYPE,
                row.id,
                HashMap::from([("value".to_owned(), Value::String(encoded))]),
            );
        }
        None => {
            txn.create(
                SETTING_TYPE,
                HashMap::from([
                    ("key".to_owned(), Value::String(key.to_owned())),
                    ("value".to_owned(), Value::String(encoded)),
                    ("autoload".to_owned(), Value::Bool(true)),
                ]),
            );
        }
    }
    Ok(())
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
