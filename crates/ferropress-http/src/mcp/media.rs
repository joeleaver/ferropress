//! Media tools. Each one calls [`crate::admin::media::service`], the code the admin's
//! media library runs, as the token's user (uploading and managing media needs the
//! `UploadMedia` capability: Author and up).

use axum::http::request::Parts;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::CallToolResult;
use rmcp::schemars::{self, JsonSchema};
use rmcp::{ErrorData, handler::server::tool::Extension, tool, tool_router};
use serde::Deserialize;
use serde_json::json;

use crate::admin::AdminError;
use crate::admin::media::service::{self, UploadInput};
use crate::admin::media::{DEFAULT_PER_PAGE, ListQuery, MAX_UPLOAD_BYTES};

use super::FerropressMcp;
use super::edit::ById;
use super::reply::{caller, refused, reply};

/// `upload_media` arguments.
#[derive(Debug, Deserialize, JsonSchema)]
pub(super) struct UploadMedia {
    /// The file name, e.g. "harbour-at-dusk.jpg" (it seeds the stored name).
    pub filename: String,
    /// The image file's bytes, base64-encoded (standard alphabet, padded). JPEG, PNG,
    /// GIF, WebP and the other formats the admin accepts; at most 25 MiB decoded.
    pub data_base64: String,
    /// Alt text describing the image for people who can't see it.
    #[serde(default)]
    pub alt: String,
    /// Old URL paths this image used to be served at, e.g. after a migration
    /// ("/wp-content/uploads/2016/06/photo.jpg" and each size variant). A request for one
    /// redirects (301) to the image's url. Optional.
    #[serde(default)]
    pub aliases: Vec<String>,
}

/// `set_media_aliases` arguments.
#[derive(Debug, Deserialize, JsonSchema)]
pub(super) struct SetAliases {
    /// The media item's id.
    pub id: u64,
    /// Every old URL path the item should answer for (paths starting with /, no query);
    /// replaces the ones it has. [] removes them all.
    pub aliases: Vec<String>,
}

/// `list_media` arguments.
#[derive(Debug, Deserialize, JsonSchema)]
pub(super) struct ListMedia {
    /// 1-based page number (default 1).
    #[serde(default)]
    pub page: Option<usize>,
    /// Items per page (default 40, at most 100).
    #[serde(default)]
    pub per_page: Option<usize>,
    /// Search the file names and alt text.
    #[serde(default)]
    pub q: Option<String>,
}

/// `set_media_alt` arguments.
#[derive(Debug, Deserialize, JsonSchema)]
pub(super) struct SetAlt {
    /// The media item's id.
    pub id: u64,
    /// The new alt text ("" removes it).
    pub alt: String,
}

#[tool_router(router = media_router, vis = "pub(super)")]
impl FerropressMcp {
    #[tool(
        description = "Upload an image to the media library, optionally with the old URL paths it used to be served at (old paths need an administrator). Answers its id and public url; put the url in a body as ![alt](url) to show it, or use the id as a featured image."
    )]
    async fn upload_media(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(args): Parameters<UploadMedia>,
    ) -> Result<CallToolResult, ErrorData> {
        let who = caller(&parts)?;
        let bytes = match decode(&args.data_base64) {
            Ok(bytes) => bytes,
            Err(e) => return Ok(refused(e)),
        };
        let input = UploadInput {
            bytes,
            filename: args.filename,
            alt: args.alt,
            aliases: args.aliases,
        };
        reply(service::upload(&self.state, &who, input).await)
    }

    #[tool(
        description = "List the media library, newest first, a page at a time: id, url, file name, alt text, size, type.",
        annotations(read_only_hint = true)
    )]
    async fn list_media(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(args): Parameters<ListMedia>,
    ) -> Result<CallToolResult, ErrorData> {
        let who = caller(&parts)?;
        let query = ListQuery {
            page: args.page.unwrap_or(1),
            per_page: args.per_page.unwrap_or(DEFAULT_PER_PAGE),
            q: args.q,
        };
        reply(service::list(&self.state, &who, query).await)
    }

    #[tool(
        description = "Get one media item: its fields, who uploaded it, where it is used, and its old URL paths (aliases).",
        annotations(read_only_hint = true)
    )]
    async fn get_media(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(ById { id }): Parameters<ById>,
    ) -> Result<CallToolResult, ErrorData> {
        let who = caller(&parts)?;
        reply(service::get(&self.state, &who, id).await)
    }

    #[tool(description = "Set a media item's alt text.")]
    async fn set_media_alt(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(SetAlt { id, alt }): Parameters<SetAlt>,
    ) -> Result<CallToolResult, ErrorData> {
        let who = caller(&parts)?;
        reply(service::set_alt(&self.state, &who, id, &alt).await)
    }

    #[tool(
        description = "Set a media item's old URL paths (aliases), replacing the ones it has: a request for any of them redirects (301) to the item's url. For keeping a migrated site's old upload links (and their size variants) working. Administrators only. Answers the item."
    )]
    async fn set_media_aliases(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(SetAliases { id, aliases }): Parameters<SetAliases>,
    ) -> Result<CallToolResult, ErrorData> {
        let who = caller(&parts)?;
        reply(service::set_aliases(&self.state, &who, id, &aliases).await)
    }

    #[tool(
        description = "Delete a media item for good (its file too). Refused while content still uses it; get_media lists where.",
        annotations(destructive_hint = true)
    )]
    async fn delete_media(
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

/// The uploaded bytes. The encoded length is checked first, so an oversized file is
/// refused without decoding it.
fn decode(data: &str) -> Result<Vec<u8>, AdminError> {
    let data = data.trim();
    if data.len() / 4 * 3 > MAX_UPLOAD_BYTES + 2 {
        return Err(AdminError::BadRequest(format!(
            "image is too large (max {MAX_UPLOAD_BYTES} bytes)"
        ))
        .on_field("data_base64"));
    }
    STANDARD.decode(data).map_err(|e| {
        AdminError::BadRequest(format!("data_base64 is not valid base64: {e}"))
            .on_field("data_base64")
    })
}
