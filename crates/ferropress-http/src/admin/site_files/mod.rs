//! The admin **Site files** API: files served as uploaded at a path of the site owner's
//! choosing, such as `/tool.html` (`ferropress_core::site_files`; the site owner's guide is
//! `docs/site-files.md`). Administrator-only ([`Capability::ManageSiteFiles`]):
//!
//! | Route | Does |
//! |---|---|
//! | `GET /admin/api/site-files` | every site file, by path, as `{"files": [...]}` |
//! | `POST /admin/api/site-files` (multipart) | upload one: `file`, `path` (default `/` + the file's name), `replace` (`true` to replace the file already there) |
//! | `DELETE /admin/api/site-files/{id}` | delete one (204) |
//!
//! The handlers only parse the request and shape the response; every rule, write and the
//! capability check live in [`service`], the layer the MCP tools call too. The path rules
//! (what may not hold a site file's path, and what a site file's path refuses in turn) are
//! in [`claims`].
//!
//! ## On the public site at once
//!
//! The page fallback serves site files from a live in-memory table that the regen loop's
//! follower reloads off its own change feed whenever a `SiteFile` row is written
//! (`ferropress_serve::site_files`), so an upload, replacement or delete is served on every
//! instance one table scan after it commits.

pub(super) mod claims;
pub mod service;

use axum::Json;
use axum::extract::multipart::MultipartError;
use axum::extract::{Multipart, Path, State};
use axum::http::StatusCode;
use serde::Serialize;

use ferropress_core::role::Capability;
use ferropress_core::site_files::MAX_FILE_BYTES;

use super::{AdminError, AuthedUser};
use crate::AppState;

pub use service::UploadSiteFile;

/// The upload route's body limit: the file cap plus room for the multipart framing and
/// the other fields.
pub const UPLOAD_BODY_LIMIT: usize = MAX_FILE_BYTES + (1 << 20);

/// One site file as the API shows it.
#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct SiteFileRow {
    pub id: u64,
    /// The path it is served at, which is also its URL on the site (`/tool.html`).
    pub path: String,
    /// The `Content-Type` it is served with, from its extension.
    pub content_type: String,
    pub byte_size: u64,
    /// The hex SHA-256 of its bytes (its `ETag`).
    pub sha256: String,
    /// When it was first uploaded (ms since the epoch).
    pub created_at: Option<i64>,
    /// When its bytes were last written (ms since the epoch).
    pub updated_at: Option<i64>,
}

/// A multipart read failure as an [`AdminError`]: past the body limit it is "too large",
/// never a malformed upload.
fn multipart_error(context: &str, e: MultipartError) -> AdminError {
    if e.status() == StatusCode::PAYLOAD_TOO_LARGE {
        AdminError::BadRequest(format!(
            "the file is too large (at most {MAX_FILE_BYTES} bytes)"
        ))
        .on_field("file")
    } else {
        AdminError::BadRequest(format!("{context}: {e}"))
    }
}

/// `GET /admin/api/site-files` — see [`service::list`].
pub async fn list(
    State(state): State<AppState>,
    who: AuthedUser,
) -> Result<Json<serde_json::Value>, AdminError> {
    let files = service::list(&state, &who).await?;
    Ok(Json(serde_json::json!({ "files": files })))
}

/// `POST /admin/api/site-files` — read the multipart body (`file`, required; `path` and
/// `replace`, optional; field order free, unknown fields ignored), then [`service::upload`].
/// 201 for a new file, 200 for a replacement. A caller without the capability is refused
/// before the body is read.
pub async fn upload(
    State(state): State<AppState>,
    who: AuthedUser,
    mut multipart: Multipart,
) -> Result<(StatusCode, Json<SiteFileRow>), AdminError> {
    who.require(Capability::ManageSiteFiles)?;

    let mut bytes: Option<Vec<u8>> = None;
    let mut filename = String::new();
    let mut path: Option<String> = None;
    let mut replace = false;
    while let Some(field) = multipart
        .next_field()
        .await
        .map_err(|e| multipart_error("malformed upload", e))?
    {
        match field.name() {
            Some("file") => {
                filename = field.file_name().unwrap_or_default().to_owned();
                let data = field
                    .bytes()
                    .await
                    .map_err(|e| multipart_error("reading the file", e))?;
                bytes = Some(data.to_vec());
            }
            Some("path") => {
                path = Some(
                    field
                        .text()
                        .await
                        .map_err(|e| multipart_error("reading the path", e))?,
                );
            }
            Some("replace") => {
                let text = field
                    .text()
                    .await
                    .map_err(|e| multipart_error("reading replace", e))?;
                replace = match text.trim() {
                    "true" | "1" | "on" => true,
                    "false" | "0" | "" => false,
                    other => {
                        return Err(AdminError::BadRequest(format!(
                            "replace must be true or false, not {other:?}"
                        ))
                        .on_field("replace"));
                    }
                };
            }
            _ => {}
        }
    }
    let bytes = bytes.ok_or_else(|| {
        AdminError::BadRequest("no file was uploaded".to_owned()).on_field("file")
    })?;
    // No path given: the file's own name at the site root, as a static file server would.
    let path = path
        .filter(|p| !p.trim().is_empty())
        .unwrap_or_else(|| format!("/{filename}"));
    let (created, row) = service::upload(
        &state,
        &who,
        UploadSiteFile {
            path,
            bytes,
            replace,
        },
    )
    .await?;
    let status = if created {
        StatusCode::CREATED
    } else {
        StatusCode::OK
    };
    Ok((status, Json(row)))
}

/// `DELETE /admin/api/site-files/{id}` — see [`service::delete`]. 204 on success.
pub async fn delete(
    State(state): State<AppState>,
    who: AuthedUser,
    Path(id): Path<u64>,
) -> Result<StatusCode, AdminError> {
    service::delete(&state, &who, id).await?;
    Ok(StatusCode::NO_CONTENT)
}
