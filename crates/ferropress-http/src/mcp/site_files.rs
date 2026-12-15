//! Site-file tools. Each one calls [`crate::admin::site_files::service`], the code the
//! admin's Site files screen runs, as the token's user (`ManageSiteFiles`:
//! Administrators), so every rule and refusal reads exactly as it does in the admin.

use axum::http::request::Parts;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::CallToolResult;
use rmcp::schemars::{self, JsonSchema};
use rmcp::{ErrorData, handler::server::tool::Extension, tool, tool_router};
use serde::Deserialize;
use serde_json::json;

use ferropress_core::site_files::MAX_FILE_BYTES;

use crate::admin::AdminError;
use crate::admin::site_files::service::{self, UploadSiteFile};

use super::FerropressMcp;
use super::edit::ById;
use super::reply::{caller, refused, reply};

/// `upload_site_file` arguments.
#[derive(Debug, Deserialize, JsonSchema)]
pub(super) struct UploadArgs {
    /// The path to serve the file at, which is its URL on this site, e.g. "/tool.html" or
    /// "/.well-known/security.txt". Letters, digits, -, _, . and ~ only, ending in an
    /// allowed extension (.html, .htm, .css, .js, .mjs, .json, .map, .webmanifest, .txt,
    /// .csv, .xml, .svg, .png, .jpg, .jpeg, .gif, .webp, .avif, .ico, .pdf, .woff, .woff2,
    /// .wasm), which sets the type it is served as.
    pub path: String,
    /// The file's contents as text (UTF-8), for a text file such as HTML, CSS or JS. Give
    /// this or data_base64, not both.
    #[serde(default)]
    pub text: Option<String>,
    /// The file's bytes, base64-encoded (standard alphabet, padded), for any file. At most
    /// 25 MiB decoded. Give this or text, not both.
    #[serde(default)]
    pub data_base64: Option<String>,
    /// Replace the file already at this path. Without it, a path that has a file is refused.
    #[serde(default)]
    pub replace: bool,
}

#[tool_router(router = site_files_router, vis = "pub(super)")]
impl FerropressMcp {
    #[tool(
        description = "Publish a file at a path of this site, served exactly as uploaded (e.g. a standalone tool page at /tool.html, its script at /tool.js, or /.well-known/security.txt). The path can't be one a post, page, archive, redirect, old media path or the site itself uses. Set replace to overwrite the file at the path. Administrators only. Answers the file: id, path, content_type, byte_size, sha256."
    )]
    async fn upload_site_file(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(args): Parameters<UploadArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        let who = caller(&parts)?;
        let bytes = match contents(args.text, args.data_base64) {
            Ok(bytes) => bytes,
            Err(e) => return Ok(refused(e)),
        };
        let input = UploadSiteFile {
            path: args.path,
            bytes,
            replace: args.replace,
        };
        reply(
            service::upload(&self.state, &who, input)
                .await
                .map(|(created, row)| json!({ "created": created, "file": row })),
        )
    }

    #[tool(
        description = "List the site files (files served as uploaded at a path of their own), by path, as `files`; each has id, path, content_type, byte_size, sha256, created_at, updated_at. Administrators only.",
        annotations(read_only_hint = true)
    )]
    async fn list_site_files(
        &self,
        Extension(parts): Extension<Parts>,
    ) -> Result<CallToolResult, ErrorData> {
        let who = caller(&parts)?;
        reply(
            service::list(&self.state, &who)
                .await
                .map(|files| json!({ "files": files })),
        )
    }

    #[tool(
        description = "Delete a site file for good: its path stops answering and is free for other use. Administrators only.",
        annotations(destructive_hint = true)
    )]
    async fn delete_site_file(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(ById { id }): Parameters<ById>,
    ) -> Result<CallToolResult, ErrorData> {
        let who = caller(&parts)?;
        reply(
            service::delete(&self.state, &who, id)
                .await
                .map(|()| json!({ "deleted": id })),
        )
    }
}

/// The file's bytes from exactly one of `text` and `data_base64`. The encoded length is
/// checked before decoding, so an oversized file is refused without decoding it.
fn contents(text: Option<String>, data_base64: Option<String>) -> Result<Vec<u8>, AdminError> {
    match (text, data_base64) {
        (Some(text), None) => Ok(text.into_bytes()),
        (None, Some(data)) => {
            let data = data.trim();
            if data.len() / 4 * 3 > MAX_FILE_BYTES + 2 {
                return Err(AdminError::BadRequest(format!(
                    "the file is too large (at most {MAX_FILE_BYTES} bytes)"
                ))
                .on_field("data_base64"));
            }
            STANDARD.decode(data).map_err(|e| {
                AdminError::BadRequest(format!("data_base64 is not valid base64: {e}"))
                    .on_field("data_base64")
            })
        }
        (Some(_), Some(_)) => Err(AdminError::BadRequest(
            "give the file as text or as data_base64, not both".to_owned(),
        )),
        (None, None) => Err(AdminError::BadRequest(
            "give the file's contents, as text or as data_base64".to_owned(),
        )),
    }
}
