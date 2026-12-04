//! The theme-options service: read and write one registered theme's declared options, with
//! the caller's [`AuthedUser`]. Needs [`Capability::ManageSettings`]; the check is here,
//! never in a handler.
//!
//! A write's validation is strict and all-or-nothing: a key the theme does not declare, an
//! out-of-range number, an unlisted choice, a wrong type, or a key both set and reset is a
//! 400 naming every bad key, and nothing is persisted. (The site-settings form clamps
//! numbers; a theme option is refused instead, so the admin sees what the theme allows.) A
//! valid write then saves and deletes one `Setting` row per key: a store fault part way
//! through is a 500 that leaves the earlier keys written, and re-sending the same write
//! completes it, since each step is idempotent.
//!
//! Resetting an option deletes its stored value, so the theme's default applies again and
//! the option leaves `saved`. Only declared options can be reset; a value stored for an
//! option the theme has since dropped is ignored by templates and never listed in `saved`.

use serde_json::{Map, Value as JsonValue};

use ferropress_core::entity::{theme_setting_key, theme_setting_prefix};
use ferropress_core::role::Capability;
use ferropress_serve::themes::settings::ThemeSettings;

use super::super::setting_refs::build_settings_dto;
use super::super::setting_store::{delete_setting, upsert_setting};
use super::super::{AdminError, AuthedUser};
use super::ThemeSettingsDto;
use crate::AppState;

/// Theme `id`'s option schema and current values. 404 for an id that is not a registered
/// theme.
pub async fn get(
    state: &AppState,
    who: &AuthedUser,
    id: &str,
) -> Result<ThemeSettingsDto, AdminError> {
    who.require(Capability::ManageSettings)?;
    let declared = state.theme.settings_of(id).ok_or(AdminError::NotFound)?;
    dto(state, id, &declared).await
}

/// Validate `values` (bare option key → value) and `reset` (bare option keys) against theme
/// `id`'s declaration, then persist the values under `theme.<id>.` and delete the stored
/// values of the reset keys (resetting one that was never saved is a no-op). Returns the
/// fresh schema and values.
pub async fn put(
    state: &AppState,
    who: &AuthedUser,
    id: &str,
    values: &Map<String, JsonValue>,
    reset: &[String],
) -> Result<ThemeSettingsDto, AdminError> {
    // Authorize, then resolve the theme (unknown id → 404), before validating or writing.
    who.require(Capability::ManageSettings)?;
    let declared = state.theme.settings_of(id).ok_or(AdminError::NotFound)?;

    let mut clean = Vec::with_capacity(values.len());
    let mut errors = Vec::new();
    for (key, value) in values {
        match declared.get(key) {
            None => errors.push(format!("{key}: the theme declares no such option")),
            Some(setting) => match setting.validate(value) {
                Ok(v) => clean.push((key, v)),
                Err(e) => errors.push(format!("{key}: {e}")),
            },
        }
    }
    for key in reset {
        if declared.get(key).is_none() {
            errors.push(format!("{key}: the theme declares no such option"));
        } else if values.contains_key(key) {
            errors.push(format!("{key}: both set and reset"));
        }
    }
    if !errors.is_empty() {
        return Err(AdminError::BadRequest(format!(
            "invalid theme options: {}",
            errors.join("; ")
        )));
    }
    for (key, value) in &clean {
        upsert_setting(state, &theme_setting_key(id, key), value).await?;
    }
    for key in reset {
        delete_setting(state, &theme_setting_key(id, key)).await?;
    }
    dto(state, id, &declared).await
}

/// The DTO for theme `id`: its label, its options as a form, their current values (the
/// stored values the declaration allows, else the defaults: what its templates see), and
/// which of those values the owner saved.
async fn dto(
    state: &AppState,
    id: &str,
    declared: &ThemeSettings,
) -> Result<ThemeSettingsDto, AdminError> {
    let prefix = theme_setting_prefix(id);
    let stored: Map<String, JsonValue> = ferropress_serve::load_theme_values(&state.store)
        .await?
        .into_iter()
        .filter(|(key, _)| key.starts_with(&prefix))
        .collect();
    let values = declared.resolve(id, &stored);
    let saved = declared.saved(id, &stored);
    let label = state
        .theme
        .choices()
        .into_iter()
        .find(|c| c.value == id)
        .map_or_else(|| id.to_owned(), |c| c.label);
    Ok(ThemeSettingsDto {
        theme: id.to_owned(),
        label,
        saved,
        settings: build_settings_dto(state, declared.form_schema(), values).await?,
    })
}
