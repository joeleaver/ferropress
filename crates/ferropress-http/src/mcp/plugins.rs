//! Plugin tools: the installed plugins and each one's settings. They call
//! [`crate::admin::plugins::service`], the code the admin's Plugins screen runs, as the
//! token's user (`ManagePlugins`: Administrators). They configure a plugin within the
//! settings form it declares; they can't install, remove or grant capabilities to one,
//! which the admin can't either (capabilities are fixed by the site's operator).

use axum::http::request::Parts;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::CallToolResult;
use rmcp::schemars::{self, JsonSchema};
use rmcp::{ErrorData, handler::server::tool::Extension, tool, tool_router};
use serde::Deserialize;
use serde_json::json;

use crate::admin::plugins::service;

use super::FerropressMcp;
use super::reply::{caller, reply};

/// A plugin, by id.
#[derive(Debug, Deserialize, JsonSchema)]
pub(super) struct PluginId {
    /// The plugin's id, as list_plugins answers it (e.g. "callout").
    pub id: String,
}

/// `update_plugin_settings` arguments.
#[derive(Debug, Deserialize, JsonSchema)]
pub(super) struct UpdatePluginSettings {
    /// The plugin's id, as list_plugins answers it.
    pub id: String,
    /// The settings to change, `key -> value`, using the keys and types
    /// get_plugin_settings' `schema` lists. Keys you leave out are unchanged; unknown
    /// keys are ignored.
    pub values: serde_json::Map<String, serde_json::Value>,
}

#[tool_router(router = plugins_router, vis = "pub(super)")]
impl FerropressMcp {
    #[tool(
        description = "List the plugins installed on this site: each one's `id` (what the other plugin tools take), `name`, and `has_settings` (whether it has a settings form you can read with get_plugin_settings and change with update_plugin_settings). Administrators only.",
        annotations(read_only_hint = true)
    )]
    async fn list_plugins(
        &self,
        Extension(parts): Extension<Parts>,
    ) -> Result<CallToolResult, ErrorData> {
        let who = caller(&parts)?;
        reply(service::list(&self.state, &who).map(|plugins| json!({ "plugins": plugins })))
    }

    #[tool(
        description = "Get one plugin's settings: `values` (key -> value, defaults filled in), the `schema` that describes each key (label, type, choices), and `refs` (the pages and other items values point at). not_found if the plugin doesn't exist or has no settings (has_settings false in list_plugins).",
        annotations(read_only_hint = true)
    )]
    async fn get_plugin_settings(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(PluginId { id }): Parameters<PluginId>,
    ) -> Result<CallToolResult, ErrorData> {
        let who = caller(&parts)?;
        reply(service::get(&self.state, &who, &id).await)
    }

    #[tool(
        description = "Change a plugin's settings: give only the keys to change. Each value is checked against the plugin's schema (a wrong type or a value outside a choice list is refused and nothing is saved); answers the settings as saved. Pages a plugin setting affects show the change when next rendered."
    )]
    async fn update_plugin_settings(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(UpdatePluginSettings { id, values }): Parameters<UpdatePluginSettings>,
    ) -> Result<CallToolResult, ErrorData> {
        let who = caller(&parts)?;
        reply(service::put(&self.state, &who, &id, &values).await)
    }
}
