//! Theme-editing tools for forks and lineage (section 7.2: `fork_theme`,
//! `get_theme_lineage`), over [`crate::admin::themes::service`] like the rest of [`super`].

use axum::http::request::Parts;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::CallToolResult;
use rmcp::schemars::{self, JsonSchema};
use rmcp::{ErrorData, handler::server::tool::Extension, tool, tool_router};
use serde::Deserialize;

use crate::admin::themes::{service, wire};

use super::super::FerropressMcp;
use super::super::reply::{caller, reply};
use super::args::ThemeOnly;

/// `fork_theme` arguments.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct Fork {
    /// The theme to copy, as list_themes gives it; the built-in theme's id copies the
    /// built-in.
    pub theme: String,
    /// The revision to copy (list_theme_revisions); its live revision if absent. The
    /// built-in has no revisions and takes none.
    #[serde(default)]
    pub revision: Option<u64>,
    /// The new theme's id: ASCII letters, digits, '-' and '_', and not any theme's id
    /// already (a deleted theme's included).
    pub new_id: String,
    /// The new theme's display name.
    pub name: String,
}

#[tool_router(router = theme_lineage_router, vis = "pub(in crate::mcp)")]
impl FerropressMcp {
    #[tool(
        description = "Copy a theme into a new theme kept in the site's store (`kind` \"store\"): its revision `revision` (default: its live one), or the built-in theme (pass its id, no revision), which can only be changed this way. `new_id` must be free; `name` is the new theme's display name. The copy's `theme.toml` gets the new id and name, its theme options start empty, and it goes through the validation gate. It is then a theme like any other: edit it with write_theme_files and publish_theme, and make the site use it with update_settings (`appearance.theme`). It has no files on the server, so it never rebases, and export_theme_changes exports it whole. Answers `id`, `revision` (its revision 1, source \"fork\", with `forked_from` {theme_id, name, number, tree_hash, ferropress_version}) and the gate's `warnings`."
    )]
    async fn fork_theme(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(Fork {
            theme,
            revision,
            new_id,
            name,
        }): Parameters<Fork>,
    ) -> Result<CallToolResult, ErrorData> {
        let who = caller(&parts)?;
        let request = wire::ForkTheme {
            revision,
            new_id,
            name,
        };
        reply(service::fork(&self.state, &who, &theme, &request).await)
    }

    #[tool(
        description = "A theme's lineage across copies (fork_theme): `ancestors`, from the root (a theme folder, or the built-in with `built_in` true and the `ferropress_version` it came from) down to the theme it was copied from, each {theme, name, revision (the revision the next one down was copied at; null for the built-in), deleted, built_in, ferropress_version}; and `descendants`, every theme copied from it directly or through other copies, breadth first, each {theme, name, forked_from_theme, forked_from_revision, depth (1 for a direct copy), deleted}. Deleted themes stay listed. Compare a copy with its source with diff_theme, naming the other theme's revision as \"<theme>@<number>\".",
        annotations(read_only_hint = true)
    )]
    async fn get_theme_lineage(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(ThemeOnly { theme }): Parameters<ThemeOnly>,
    ) -> Result<CallToolResult, ErrorData> {
        let who = caller(&parts)?;
        reply(service::lineage(&self.state, &who, &theme).await)
    }
}
