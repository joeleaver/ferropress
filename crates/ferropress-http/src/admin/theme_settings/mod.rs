//! Theme options: read and write the options the site's themes declare (`[settings]` in a
//! theme's `theme.toml`). Gated on [`Capability::ManageSettings`] (Administrator only), in
//! [`service`], the layer every admin surface (these handlers, the MCP tools) calls.
//!
//! The wire shape is the site-settings one ([`SettingsDto`]: a [`FormSchema`] plus values),
//! keyed by the option's BARE key, with the theme it belongs to. Values persist under
//! `theme.<id>.<key>` ([`theme_setting_key`]); this layer owns the prefix, so a write can only
//! land in a registered theme's own namespace.
//!
//! [`Capability::ManageSettings`]: ferropress_core::role::Capability::ManageSettings
//! [`FormSchema`]: ferropress_render_form::FormSchema
//! [`theme_setting_key`]: ferropress_core::entity::theme_setting_key

use axum::Json;
use axum::extract::{Path, State};
use serde::Serialize;

use super::settings::{PutSettingsRequest, SettingsDto};
use super::{AdminError, AdminJson, AuthedUser};
use crate::AppState;

pub mod service;

/// A theme's options: which theme, its schema and its current values.
#[derive(Serialize)]
pub struct ThemeSettingsDto {
    /// The theme's id (the `appearance.theme` value).
    pub theme: String,
    /// The theme's human label.
    pub label: String,
    #[serde(flatten)]
    pub settings: SettingsDto,
}

/// `GET /admin/api/appearance/settings`: the options of the theme the site renders now.
pub async fn get_active(
    State(state): State<AppState>,
    who: AuthedUser,
) -> Result<Json<ThemeSettingsDto>, AdminError> {
    let id = state.theme.rendered_id();
    service::get(&state, &who, &id).await.map(Json)
}

/// `PUT /admin/api/appearance/settings`: write options of the theme the site renders now.
pub async fn put_active(
    State(state): State<AppState>,
    who: AuthedUser,
    AdminJson(body): AdminJson<PutSettingsRequest>,
) -> Result<Json<ThemeSettingsDto>, AdminError> {
    let id = state.theme.rendered_id();
    service::put(&state, &who, &id, &body.values)
        .await
        .map(Json)
}

/// `GET /admin/api/themes/{id}/settings`: the options of any registered theme.
pub async fn get(
    State(state): State<AppState>,
    who: AuthedUser,
    Path(id): Path<String>,
) -> Result<Json<ThemeSettingsDto>, AdminError> {
    service::get(&state, &who, &id).await.map(Json)
}

/// `PUT /admin/api/themes/{id}/settings`: write options of any registered theme (each keeps
/// its own values, so a theme can be set up before it is switched to).
pub async fn put(
    State(state): State<AppState>,
    who: AuthedUser,
    Path(id): Path<String>,
    AdminJson(body): AdminJson<PutSettingsRequest>,
) -> Result<Json<ThemeSettingsDto>, AdminError> {
    service::put(&state, &who, &id, &body.values)
        .await
        .map(Json)
}
