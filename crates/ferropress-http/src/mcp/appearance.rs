//! Appearance tools: a theme's own options (what its `theme.toml` declares under
//! `[settings]`). They call [`crate::admin::theme_settings::service`], the code the admin's
//! Appearance screen runs, as the token's user (`ManageSettings`: Administrators). Which
//! theme the site uses is a site setting (`appearance.theme`), covered by
//! `get_settings`/`update_settings`.

use axum::http::request::Parts;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::CallToolResult;
use rmcp::schemars::{self, JsonSchema};
use rmcp::{ErrorData, handler::server::tool::Extension, tool, tool_router};
use serde::Deserialize;

use crate::admin::theme_settings::service;

use super::FerropressMcp;
use super::reply::{caller, reply};

/// `get_theme_settings` arguments.
#[derive(Debug, Deserialize, JsonSchema)]
pub(super) struct GetThemeSettings {
    /// The theme's id, e.g. "minimal". Omit it for the theme the site renders now. The
    /// registered themes are the choices of the `appearance.theme` field in get_settings'
    /// `schema`.
    #[serde(default)]
    pub theme: Option<String>,
}

/// `update_theme_settings` arguments. Any other argument is refused, so a misspelt
/// `reset` can't pass as a no-op write.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct UpdateThemeSettings {
    /// The theme's id, e.g. "minimal". Omit it for the theme the site renders now. Any
    /// registered theme can be set up, active or not; each keeps its own values.
    #[serde(default)]
    pub theme: Option<String>,
    /// Options to save, `key -> value`, using the keys and types get_theme_settings'
    /// `schema` lists. Keys you leave out are unchanged.
    #[serde(default)]
    pub values: serde_json::Map<String, serde_json::Value>,
    /// Option keys to reset: their saved value is deleted and the theme's default applies
    /// again. A key can't be both in `values` and here.
    #[serde(default)]
    pub reset: Vec<String>,
}

#[tool_router(router = appearance_router, vis = "pub(super)")]
impl FerropressMcp {
    #[tool(
        description = "Get a theme's own options (what the theme declares it can be configured with): `theme` (its id), `label`, the `schema` describing each option (label, type, range or choices, default), `values` (every option's current value, the saved one or else the theme's default), and `saved` (the keys whose value was saved; a key not listed shows the default). Use `saved` to avoid overwriting a choice someone already made.",
        annotations(read_only_hint = true)
    )]
    async fn get_theme_settings(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(GetThemeSettings { theme }): Parameters<GetThemeSettings>,
    ) -> Result<CallToolResult, ErrorData> {
        let who = caller(&parts)?;
        let id = theme.unwrap_or_else(|| self.state.theme.rendered_id());
        reply(service::get(&self.state, &who, &id).await)
    }

    #[tool(
        description = "Change a theme's own options: save `values` and/or `reset` keys to the theme's default. Every key is checked against the theme's schema (an undeclared key, a value out of range or not among the choices, or a key both set and reset is refused, naming each bad key, and nothing is saved). The public site shows the change within moments, with no restart. Answers what get_theme_settings answers, after the change."
    )]
    async fn update_theme_settings(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(UpdateThemeSettings {
            theme,
            values,
            reset,
        }): Parameters<UpdateThemeSettings>,
    ) -> Result<CallToolResult, ErrorData> {
        let who = caller(&parts)?;
        let id = theme.unwrap_or_else(|| self.state.theme.rendered_id());
        reply(service::put(&self.state, &who, &id, &values, &reset).await)
    }
}
