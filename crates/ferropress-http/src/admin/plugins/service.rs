//! The Plugins service: list the installed plugins and read/write one plugin's
//! settings, callable by any admin surface (the HTTP handlers in [`super`] and the MCP
//! tools) with the caller's [`AuthedUser`]. Every call needs
//! [`Capability::ManagePlugins`] (Administrator); the check is here, never in a
//! handler.
//!
//! A write is validated against the plugin's own schema (the whitelist) and persisted
//! under the host-owned `plugin.{id}.` namespace; see [`super`] for why that prefix is
//! the security boundary.

use serde_json::Value as JsonValue;

use ferropress_core::entity::{plugin_setting_key, plugin_setting_prefix};
use ferropress_core::role::Capability;
use ferropress_render_form::{FormSchema, PluginDescriptor};

use super::super::setting_refs::build_settings_dto;
use super::super::setting_store::save_settings;
use super::super::settings::SettingsDto;
use super::super::{AdminError, AuthedUser};
use crate::AppState;

/// The installed plugins (id, name, whether configurable), sorted by name (then id)
/// for a stable list.
pub fn list(state: &AppState, who: &AuthedUser) -> Result<Vec<PluginDescriptor>, AdminError> {
    who.require(Capability::ManagePlugins)?;
    let mut plugins = state.plugins.plugins();
    plugins.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.id.cmp(&b.id)));
    Ok(plugins)
}

/// Plugin `id`'s config schema + current values (defaults overlaid with its stored
/// `plugin.{id}.*` settings). [`AdminError::NotFound`] if the plugin is unknown or
/// ships no settings form.
pub async fn get(state: &AppState, who: &AuthedUser, id: &str) -> Result<SettingsDto, AdminError> {
    who.require(Capability::ManagePlugins)?;
    let schema = schema_of(state, id)?;
    let values = read_plugin_values(state, id, &schema).await?;
    build_settings_dto(state, schema, values).await
}

/// Validate `values` (a sparse `bare key -> value` map) against plugin `id`'s schema
/// and persist each one under the plugin's namespace. Unknown keys are dropped (the
/// schema is the whitelist); a type/URL/vocabulary error is
/// [`AdminError::BadRequest`] and nothing is written. Answers the fresh schema +
/// values.
pub async fn put(
    state: &AppState,
    who: &AuthedUser,
    id: &str,
    values: &serde_json::Map<String, JsonValue>,
) -> Result<SettingsDto, AdminError> {
    // Authorize, then resolve the schema (unknown id → 404) BEFORE validating or
    // writing anything — a write can only ever target a real plugin's namespace.
    who.require(Capability::ManagePlugins)?;
    let schema = schema_of(state, id)?;

    let clean = schema.coerce_values(values).map_err(|errs| {
        let detail = errs
            .iter()
            .map(|e| format!("{}: {}", e.key, e.message))
            .collect::<Vec<_>>()
            .join("; ");
        AdminError::BadRequest(format!("invalid settings — {detail}"))
    })?;

    // Persist each BARE key under the host-owned `plugin.{id}.` namespace, all in one
    // transaction; a media field keeps its usage set in it (`media_holders`).
    let prefix = plugin_setting_prefix(id);
    let entries: Vec<(String, JsonValue)> = clean
        .into_iter()
        .map(|(bare, value)| (plugin_setting_key(id, &bare), value))
        .collect();
    let defaults = schema
        .defaults()
        .into_iter()
        .map(|(bare, value)| (plugin_setting_key(id, &bare), value))
        .collect();
    save_settings(state, &entries, &defaults, |key| {
        key.strip_prefix(&prefix).unwrap_or(key).to_owned()
    })
    .await?;

    let values = read_plugin_values(state, id, &schema).await?;
    build_settings_dto(state, schema, values).await
}

/// Plugin `id`'s settings schema, or [`AdminError::NotFound`].
fn schema_of(state: &AppState, id: &str) -> Result<FormSchema, AdminError> {
    state
        .plugins
        .settings_schema(id)
        .ok_or(AdminError::NotFound)
}

/// The current value for every schema key of plugin `id`: the schema defaults (BARE
/// keys) overlaid with any stored `plugin.{id}.*` `Setting` row (prefix stripped back
/// to the bare key). Delegates to the shared [`ferropress_serve::overlay_settings`]
/// loader — the SAME single overlay rule the site-settings read uses — passing a
/// prefix-strip mapping, so the form and the plugin's own `fp_get_setting` reads
/// resolve a setting identically and the two paths can never drift.
pub(in crate::admin) async fn read_plugin_values(
    state: &AppState,
    id: &str,
    schema: &FormSchema,
) -> Result<serde_json::Map<String, JsonValue>, AdminError> {
    let prefix = plugin_setting_prefix(id);
    Ok(
        ferropress_serve::overlay_settings(&state.store, schema.defaults(), |key| {
            key.strip_prefix(&prefix).map(str::to_owned)
        })
        .await?,
    )
}
