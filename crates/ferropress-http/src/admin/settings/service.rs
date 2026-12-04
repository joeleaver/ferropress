//! The Settings service: read and write the site settings, callable by any admin
//! surface (the HTTP handlers in [`super`] and the MCP tools) with the caller's
//! [`AuthedUser`]. Both need [`Capability::ManageSettings`] (Administrator); the check
//! is here, never in a handler.

use serde_json::Value as JsonValue;

use ferropress_core::role::Capability;
use ferropress_render_form::schema_for_settings;

use super::super::setting_refs::build_settings_dto;
use super::super::setting_store::upsert_setting;
use super::super::{AdminError, AuthedUser};
use super::SettingsDto;
use crate::AppState;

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

    for (key, value) in &clean {
        upsert_setting(state, key, value).await?;
    }

    let values = read_values(state).await?;
    build_settings_dto(state, schema, values).await
}

/// The current value for every schema key: the schema defaults overlaid with any
/// stored `Setting`. Delegates to the shared serve-side loader
/// ([`ferropress_serve::load_values`]) so the admin form and the public read path
/// resolve a stored setting by exactly ONE overlay rule — the form and the served
/// page can never disagree about what a setting means.
async fn read_values(state: &AppState) -> Result<serde_json::Map<String, JsonValue>, AdminError> {
    Ok(ferropress_serve::load_values(&state.store).await?)
}
