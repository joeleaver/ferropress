//! Theme-deletion tools (section 7.2, P3: `delete_theme`, `restore_theme`, and
//! `list_deleted_themes`, the list the admin's "Deleted themes" shows), over
//! [`crate::admin::themes::service`] like the rest of [`super`].

use axum::http::request::Parts;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::CallToolResult;
use rmcp::{ErrorData, handler::server::tool::Extension, tool, tool_router};

use crate::admin::themes::service;
use crate::admin::themes::wire::DeletedThemeList;

use super::super::FerropressMcp;
use super::super::reply::{caller, reply};
use super::args::ThemeOnly;

#[tool_router(router = theme_delete_router, vis = "pub(in crate::mcp)")]
impl FerropressMcp {
    #[tool(
        description = "Delete a theme kept in the site's store (`kind` \"store\" in list_themes: a copy made with fork_theme, or a zip import) that the site is not using. The theme stops being served and leaves list_themes, but all of it is kept: its revisions stay readable (list_theme_revisions, diff_theme), its draft and its theme options wait for restore_theme, and its id stays reserved. Themes copied from it are left alone: they keep working, and get_theme_lineage still names it, with `deleted` true; it can't be copied any more while deleted. Refused, saying why: the built-in theme, a theme folder on the server (`kind` \"files\": remove its folder from the site's files instead), the theme the site uses (switch `appearance.theme` with update_settings first), and a theme already deleted. Answers `conflict` if the site's theme changed while it ran: look again and retry. Answers {}."
    )]
    async fn delete_theme(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(ThemeOnly { theme }): Parameters<ThemeOnly>,
    ) -> Result<CallToolResult, ErrorData> {
        let who = caller(&parts)?;
        reply(service::delete_theme(&self.state, &who, &theme).await)
    }

    #[tool(
        description = "Restore a deleted theme (list_deleted_themes names them): it is served again at the live revision it had, with its draft and theme options as they were, and is back in list_themes. Refused for a theme that is not deleted. Answers {}."
    )]
    async fn restore_theme(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(ThemeOnly { theme }): Parameters<ThemeOnly>,
    ) -> Result<CallToolResult, ErrorData> {
        let who = caller(&parts)?;
        reply(service::restore_theme(&self.state, &who, &theme).await)
    }

    #[tool(
        description = "List the deleted themes, which restore_theme brings back, the most recently deleted first: `themes`, each {id, name, deleted_at (epoch milliseconds), deleted_by (the person's name), via_token ({id, hint, name} when they used an API token, else null), live_revision, head, forked_from (the theme it was copied from, or null)}.",
        annotations(read_only_hint = true)
    )]
    async fn list_deleted_themes(
        &self,
        Extension(parts): Extension<Parts>,
    ) -> Result<CallToolResult, ErrorData> {
        let who = caller(&parts)?;
        reply(
            service::deleted_themes(&self.state, &who)
                .await
                .map(|themes| DeletedThemeList { themes }),
        )
    }
}
