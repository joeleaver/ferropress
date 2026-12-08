//! The Settings service: read and write the site settings, callable by any admin
//! surface (the HTTP handlers in [`super`] and the MCP tools) with the caller's
//! [`AuthedUser`]. Both need [`Capability::ManageSettings`] (Administrator); the check
//! is here, never in a handler.
//!
//! A save is one store transaction: every changed key, or none. When it makes a theme the
//! site's (`appearance.theme`), it bumps that theme's activation token, guarded, and so does
//! a delete of the theme, so a save and a delete racing can't leave the site naming a deleted
//! theme (`ferropress_serve::themes::stored`'s `active` module).

use std::collections::HashMap;

use serde_json::Value as JsonValue;

use ferropress_core::SETTING_TYPE;
use ferropress_core::error::CoreError;
use ferropress_core::role::Capability;
use ferropress_core::txn::Transaction;
use ferropress_core::value::{Object, TypeName, Value};
use ferropress_render_form::schema_for_settings;
use ferropress_serve::themes::stored::{ACTIVE_THEME_KEY, StoredThemes};

use super::super::setting_refs::build_settings_dto;
use super::super::setting_store::stage_setting;
use super::super::themes::service::refusal;
use super::super::{AdminError, AuthedUser};
use super::SettingsDto;
use crate::AppState;

/// How many times a save reads again and retries after another write moved what it was
/// guarded on (another save, or a delete of the theme it makes the site's) before answering
/// `conflict`.
const SAVE_ATTEMPTS: usize = 8;

/// The settings schema + current values.
pub async fn get(state: &AppState, who: &AuthedUser) -> Result<SettingsDto, AdminError> {
    who.require(Capability::ManageSettings)?;
    // The Appearance picker's options are the runtime-loaded themes (plus the current id, so a
    // removed active theme still round-trips) — supplied by the live theme handle.
    let schema = schema_for_settings(&state.theme.choices());
    let values = read_values(state).await?;
    build_settings_dto(state, schema, values).await
}

/// Validate a submission against the schema and persist
/// each changed key. Returns the fresh schema + values so the client re-syncs.
pub async fn put(
    state: &AppState,
    who: &AuthedUser,
    values: &serde_json::Map<String, JsonValue>,
) -> Result<SettingsDto, AdminError> {
    // Authorize BEFORE touching or validating anything.
    who.require(Capability::ManageSettings)?;

    // Build the schema with the live theme choices so a valid loaded-theme id (and the
    // current-but-unlisted value, offered as "(unavailable)") passes Select coercion.
    let schema = schema_for_settings(&state.theme.choices());
    // Validate + normalize against the schema. Unknown keys dropped; a type
    // mismatch / unsafe URL / out-of-vocabulary choice is a 400 (never persisted).
    let clean = schema.coerce_values(values).map_err(|errs| {
        let detail = errs
            .iter()
            .map(|e| format!("{}: {}", e.key, e.message))
            .collect::<Vec<_>>()
            .join("; ");
        AdminError::BadRequest(format!("invalid settings — {detail}"))
    })?;

    save(state, &clean).await?;

    let values = read_values(state).await?;
    build_settings_dto(state, schema, values).await
}

/// Store `clean` (validated values) in one transaction (module docs): a key whose stored
/// value already equals its new one is left alone; any other is updated or created. A
/// theme made the site's is guarded against being deleted meanwhile, and refused with `400` on
/// `appearance.theme` when it is. A transaction that lost a race is read again and retried.
/// Nothing is written unless the whole save is.
async fn save(
    state: &AppState,
    clean: &serde_json::Map<String, JsonValue>,
) -> Result<(), AdminError> {
    let themes = StoredThemes::new(state.store.clone(), state.blobs.clone());
    for _ in 0..SAVE_ATTEMPTS {
        let rows: HashMap<String, Object> = state
            .store
            .scan(&TypeName::from(SETTING_TYPE))
            .await?
            .into_iter()
            .filter_map(|row| match row.get("key") {
                Some(Value::String(key)) => Some((key.clone(), row)),
                _ => None,
            })
            .collect();
        let mut txn = Transaction::new();
        for (key, value) in clean {
            let row = rows.get(key);
            if row.and_then(stored_value).as_ref() == Some(value) {
                continue;
            }
            stage_setting(&mut txn, row, key, value)?;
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
        match state.store.transaction(txn).await {
            Ok(_) => return Ok(()),
            // Another writer moved a guarded row, created a key first, or removed a row
            // this save updates: read again.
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

/// The current value for every schema key: the schema defaults overlaid with any
/// stored `Setting`. Delegates to the shared serve-side loader
/// ([`ferropress_serve::load_values`]) so the admin form and the public read path
/// resolve a stored setting by exactly ONE overlay rule — the form and the served
/// page can never disagree about what a setting means.
async fn read_values(state: &AppState) -> Result<serde_json::Map<String, JsonValue>, AdminError> {
    Ok(ferropress_serve::load_values(&state.store).await?)
}
