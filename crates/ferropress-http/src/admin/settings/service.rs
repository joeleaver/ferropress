//! The Settings service: read and write the site settings, callable by any admin
//! surface (the HTTP handlers in [`super`] and the MCP tools) with the caller's
//! [`AuthedUser`]. Both need [`Capability::ManageSettings`] (Administrator); the check
//! is here, never in a handler.
//!
//! A save is one store transaction: every changed key, or none. When it makes a theme the
//! site's (`appearance.theme`), it bumps that theme's activation token, guarded, and so does
//! a delete of the theme, so a save and a delete racing can't leave the site naming a deleted
//! theme (`ferropress_serve::themes::stored`'s `active` module). A key that holds a media id
//! (the logo) replaces its media usage set in the same transaction, so the media it picks
//! can't be deleted under it (`media_holders`). The save itself is
//! [`save_settings`](super::super::setting_store::save_settings), shared with plugin settings.

use serde_json::Value as JsonValue;

use ferropress_core::role::Capability;
use ferropress_render_form::schema_for_settings;

use super::super::setting_refs::build_settings_dto;
use super::super::setting_store::save_settings;
use super::super::{AdminError, AuthedUser};
use super::SettingsDto;
use super::{analytics, reading};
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
    let mut clean = schema.coerce_values(values).map_err(|errs| {
        let detail = errs
            .iter()
            .map(|e| format!("{}: {}", e.key, e.message))
            .collect::<Vec<_>>()
            .join("; ");
        AdminError::BadRequest(format!("invalid settings — {detail}"))
    })?;

    // The rules that need the store (the posts page must be a published page, and not the
    // homepage too), checked against what is stored now.
    let current = read_values(state).await?;
    reading::check(state, &current, &clean).await?;
    // The analytics id must be in the chosen provider's format (and is saved canonical).
    analytics::check(&current, &mut clean)?;

    let entries: Vec<(String, JsonValue)> = clean.into_iter().collect();
    save_settings(state, &entries, &schema.defaults(), str::to_owned).await?;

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
