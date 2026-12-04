//! Plugin configuration: list installed plugins and read/write a plugin's settings
//! through the SAME declarative form-schema machinery as the site-settings page
//! ([`FormSchema`](ferropress_render_form::FormSchema)).
//! Gated on [`Capability::ManagePlugins`](ferropress_core::role::Capability::ManagePlugins)
//! (Administrator only). The handlers here only parse and shape; the rules and the
//! capability check are in [`service`], the layer the MCP tools call too.
//!
//! The plugin ships the schema (a `[settings]` table in its `plugin.toml`, surfaced
//! by the [`PluginCatalog`](ferropress_render_form::PluginCatalog) port); the admin renders it with the very same
//! `FormSchemaRenderer` and this validates a submission against it. So an untrusted
//! `PUT` can only ever write keys the plugin's schema declares, coerced to each
//! widget's type — and only under the plugin's OWN `Setting`-key namespace.
//!
//! ## Namespacing — the security boundary
//! A plugin's config uses BARE field keys (e.g. `default_variant`). The service
//! owns the persisted key: `plugin.{id}.{bare}` (via
//! [`plugin_setting_key`](ferropress_core::entity::plugin_setting_key)). The plugin
//! never supplies the prefix, so a plugin's settings can neither collide with core
//! (`site.*`) nor with another plugin's — mirroring the `content:write` `set_meta`
//! namespacing. The plugin id in the URL is validated against the catalog before any
//! write (an unknown id 404s), so a write only ever lands under a real plugin's
//! namespace.

use axum::Json;
use axum::extract::{Path, State};

use ferropress_render_form::PluginDescriptor;

use super::settings::{PutSettingsRequest, SettingsDto};
use super::{AdminError, AdminJson, AuthedUser};
use crate::AppState;

pub mod service;

pub(super) use service::read_plugin_values;

/// `GET /admin/api/plugins` — see [`service::list`].
pub async fn list(
    State(state): State<AppState>,
    who: AuthedUser,
) -> Result<Json<Vec<PluginDescriptor>>, AdminError> {
    service::list(&state, &who).map(Json)
}

/// `GET /admin/api/plugins/{id}/settings` — see [`service::get`].
pub async fn get(
    State(state): State<AppState>,
    who: AuthedUser,
    Path(id): Path<String>,
) -> Result<Json<SettingsDto>, AdminError> {
    service::get(&state, &who, &id).await.map(Json)
}

/// `PUT /admin/api/plugins/{id}/settings` — see [`service::put`].
pub async fn put(
    State(state): State<AppState>,
    who: AuthedUser,
    Path(id): Path<String>,
    AdminJson(body): AdminJson<PutSettingsRequest>,
) -> Result<Json<SettingsDto>, AdminError> {
    service::put(&state, &who, &id, &body.values)
        .await
        .map(Json)
}
