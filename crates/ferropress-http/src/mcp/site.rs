//! Site tools: who you are, and the site settings. The settings tools call
//! [`crate::admin::settings::service`], the code the admin's Settings screen runs, as
//! the token's user (`ManageSettings`: Administrators).

use axum::http::request::Parts;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::CallToolResult;
use rmcp::schemars::{self, JsonSchema};
use rmcp::{ErrorData, handler::server::tool::Extension, tool, tool_router};
use serde::Deserialize;

use crate::admin::settings::service;

use super::FerropressMcp;
use super::reply::{caller, reply};

/// `update_settings` arguments.
#[derive(Debug, Deserialize, JsonSchema)]
pub(super) struct UpdateSettings {
    /// The settings to change, `key -> value`, using the keys and types get_settings'
    /// `schema` lists. Keys you leave out are unchanged; unknown keys are ignored.
    pub values: serde_json::Map<String, serde_json::Value>,
}

#[tool_router(router = site_router, vis = "pub(super)")]
impl FerropressMcp {
    #[tool(
        description = "Who this token acts as (id, username, display name, role) and the site's time zone, which every publish date is in.",
        annotations(read_only_hint = true)
    )]
    async fn whoami(
        &self,
        Extension(parts): Extension<Parts>,
    ) -> Result<CallToolResult, ErrorData> {
        let who = caller(&parts)?;
        reply(Ok::<_, crate::admin::AdminError>(
            crate::admin::auth::whoami(&self.state, who),
        ))
    }

    #[tool(
        description = "Get the site settings: `values` (key -> value), the `schema` that describes each key (label, type, choices), and `refs` (the pages and other items values point at).",
        annotations(read_only_hint = true)
    )]
    async fn get_settings(
        &self,
        Extension(parts): Extension<Parts>,
    ) -> Result<CallToolResult, ErrorData> {
        let who = caller(&parts)?;
        reply(service::get(&self.state, &who).await)
    }

    #[tool(
        description = "Change site settings: give only the keys to change. Each value is checked against the schema, and every change is saved together or not at all; answers the settings as saved. `appearance.theme` can't name a deleted theme (restore_theme it first). `reading.page_for_posts` (the posts page: its address lists the posts, with /page/2 and on, while `reading.show_on_front` is \"page\") must be a published page and can't be the `reading.page_on_front` page too. Analytics (off by default): set `analytics.provider` to \"ga4\" with `analytics.id` a GA4 measurement ID (G- then letters and digits, as in G-ABC123XYZ9; refused on `analytics.id` otherwise), and core adds Google's gtag snippet to every public page's head; \"none\" turns it off (the id is then kept as sent, unchecked, and checked when a provider is chosen again). `formatting.texturize` true shows quotes, apostrophes and dashes curled as WordPress does (display only: stored text and code stay as typed); a WordPress import turns it on unless a value is stored (false on a site where it was never on stores nothing, being the default, so turn it off after the import to keep it off). `discussion.comments_open` false closes comments on every post and page, old ones included, whatever each one's own `comments_open` says (approved comments stay shown, moderation goes on); true, the default, leaves each one's own setting in force."
    )]
    async fn update_settings(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(UpdateSettings { values }): Parameters<UpdateSettings>,
    ) -> Result<CallToolResult, ErrorData> {
        let who = caller(&parts)?;
        reply(service::put(&self.state, &who, &values).await)
    }
}
