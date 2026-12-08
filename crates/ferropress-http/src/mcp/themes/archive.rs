//! Theme-archive tools (section 7.2, P3): importing a zip of a theme folder as a new
//! store-owned theme, over [`crate::admin::themes::service`] like the rest of [`super`].
//! The zip form of an export is `export_theme_changes` with `format: "zip"` ([`super::history`]).

use axum::http::request::Parts;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::CallToolResult;
use rmcp::{ErrorData, handler::server::tool::Extension, tool, tool_router};

use crate::admin::AdminError;
use crate::admin::themes::routes::MAX_IMPORT_ARCHIVE_BYTES;
use crate::admin::themes::service;

use super::super::FerropressMcp;
use super::super::reply::{caller, refused, reply};
use super::args::Import;

#[tool_router(router = theme_archive_router, vis = "pub(in crate::mcp)")]
impl FerropressMcp {
    #[tool(
        description = "Import a theme from a zip archive of its folder, as a new theme that lives only in the site's store (kind \"store\"), its revision 1 with source \"import\". `zip_base64` is the archive (standard base64): theme.toml at its top, or inside one top-level folder; only theme.toml, the templates and assets/ are taken, and anything else is listed in `ignored`. The theme's id is the one its theme.toml declares, and must be free. The archive is refused as invalid_input on `archive`, its `problems` naming each path, when it is unsafe (paths leaving the folder, links, duplicates, names differing only in case) or too big (a text file over 1 MiB, an asset over 16 MiB, 64 MiB of assets, 4096 asset files); and as invalid_input with the gate's `problems` when the theme fails validation. Nothing is stored unless the whole import succeeds. Answers `id`, `name`, `revision` (as list_theme_revisions gives one), the gate's `warnings`, `folder` (the top-level folder it was in, or null) and `ignored`. The site keeps rendering its current theme until `appearance.theme` names the new one (update_settings)."
    )]
    async fn import_theme(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(Import {
            zip_base64,
            message,
        }): Parameters<Import>,
    ) -> Result<CallToolResult, ErrorData> {
        let who = caller(&parts)?;
        let archive = match decode(&zip_base64) {
            Ok(archive) => archive,
            Err(e) => return Ok(refused(e)),
        };
        let message = message.unwrap_or_default();
        reply(service::import(&self.state, &who, archive, &message).await)
    }
}

/// The archive's bytes. The encoded length is checked first, so an archive larger than the
/// admin route takes is refused without decoding it.
fn decode(data: &str) -> Result<Vec<u8>, AdminError> {
    let data = data.trim();
    if data.len() / 4 * 3 > MAX_IMPORT_ARCHIVE_BYTES + 2 {
        return Err(AdminError::BadRequest(format!(
            "the archive is too large (max {MAX_IMPORT_ARCHIVE_BYTES} bytes)"
        ))
        .on_field("zip_base64"));
    }
    STANDARD.decode(data).map_err(|e| {
        AdminError::BadRequest(format!("zip_base64 is not valid base64: {e}"))
            .on_field("zip_base64")
    })
}
