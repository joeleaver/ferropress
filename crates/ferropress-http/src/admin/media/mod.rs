//! Media: upload, and the media library (browse, inspect, edit and delete uploaded
//! media).
//!
//! | Route | Does |
//! |---|---|
//! | `POST /admin/api/media` (multipart) | upload an image (`file`, optional `alt`, any number of `alias`) |
//! | `GET /admin/api/media?page=&per_page=&q=` | one page of the library, newest first |
//! | `GET /admin/api/media/{id}` | one item's details + where it is used |
//! | `PUT /admin/api/media/{id}` | edit its alt text |
//! | `PUT /admin/api/media/{id}/aliases` | set its old URL paths (`{"aliases": [...]}`) |
//! | `DELETE /admin/api/media/{id}` | delete it — refused (409) while it is used |
//!
//! The handlers here only parse the request and shape the response; every rule, write
//! and capability check is in [`service`], the layer the MCP tools call too.
//!
//! ## Upload
//!
//! Gated on [`Capability::UploadMedia`](ferropress_core::role::Capability::UploadMedia)
//! (Author+). Stores the original bytes in the
//! [`BlobStore`](ferropress_core::ports::BlobStore), creates a `Media` row, attributes it
//! to the uploader, and returns the new id + its served URL so the editor can insert an
//! image block that round-trips. A failure leaves no orphan row or bytes.
//!
//! ### Trust boundary
//!
//! The image type + dimensions come from SNIFFING the bytes (`imagesize`), never the
//! client's `Content-Type`: a request claiming `image/png` but carrying a script, or
//! a format we don't serve, is rejected with 400. `blob_key` is derived from a fresh
//! `uuid` (so it can't collide with the `@unique` constraint or embed a hostile
//! filename), and the raw filename is kept only as display metadata.
//!
//! ## Who may do what in the library
//!
//! Every route needs `UploadMedia` (Author+), the bar for uploading. Then authorship
//! scopes it exactly like posts: Editor+ (`EditOthersContent`) sees and manages the whole
//! library; an Author sees and manages only what they uploaded. Media with no
//! `uploaded_by` (a CLI or legacy upload) belongs to no one, so only Editor+ reach it. An
//! Author asking for someone else's item gets 403, the same answer the post routes give.
//!
//! ## Old URL paths (aliases)
//!
//! An item can answer for the paths it used to be served at before a migration
//! (`/wp-content/uploads/2016/06/photo.jpg` and its size variants): a request for one is a
//! `301` to the item's current URL. The detail lists them; `PUT …/aliases` replaces them as
//! a set; an upload may carry them (`alias` parts), checked before anything is stored.
//! Each is a public redirect, so setting them (or uploading with any) needs
//! `ManageRedirects` (Administrator) as well. See [`aliases`] and
//! [`ferropress_core::media_aliases`].
//!
//! ## Deleting media that is still used
//!
//! Refused with 409 naming each use ([`media_usage`](super::media_usage) explains
//! why a cascade would be wrong). The detail response carries the same list, so
//! the admin shows it before the author even tries.

use axum::Json;
use axum::extract::multipart::MultipartError;
use axum::extract::{Multipart, Path, Query, State};
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};

use ferropress_core::role::Capability;

use super::media_usage::MediaUse;
use super::{AdminError, AdminJson, AuthedUser};
use crate::AppState;

mod aliases;
mod image;
pub mod service;

pub use service::UploadInput;

/// Max accepted image size, per file. The upload route sets a body limit a little
/// above this (see [`api_routes`](super::api_routes)) to leave room for multipart
/// framing; this constant is the semantic per-file cap: the upload handler checks each
/// multipart part against it, and [`service::upload`] checks the bytes it is given.
pub const MAX_UPLOAD_BYTES: usize = 25 * 1024 * 1024;

/// Max accepted alt-text length (bytes). Alt text is a short a11y description; a cap
/// stops a caller stuffing megabytes into `alt_text` AND the `@vectorize` `plaintext`
/// source (which would bloat the row + the embedding queue).
pub(super) const MAX_ALT_BYTES: usize = 2000;

/// Max accepted image dimension (px, per side). Rejects a small file that DECLARES
/// enormous dimensions (a decompression bomb) before it can be stored and later served
/// to public viewers, whose browsers would decode it to a huge bitmap.
pub(super) const MAX_IMAGE_DIMENSION: usize = 20_000;

/// Items per page when the client doesn't say.
pub const DEFAULT_PER_PAGE: usize = 40;
/// The most items one page may hold.
pub const MAX_PER_PAGE: usize = 100;

/// `POST /admin/api/media` success body: the new media id + its served URL (the same
/// `/media/{id}` the public page renders and the bridge reverses on save).
#[derive(Serialize)]
pub struct UploadResponse {
    pub id: u64,
    pub url: String,
    pub width: u32,
    pub height: u32,
    pub mime_type: String,
    /// The item's old URL paths, in their stored form (empty when none were given).
    pub aliases: Vec<String>,
}

/// One row in the media library: the object `id` (echoed back by a picker to set a
/// media reference) and its served `url` (`/media/{uuid}`, for the thumbnail), plus
/// enough metadata to label the grid. The unguessable uuid lives only inside `url`,
/// keeping the id an authenticated-admin handle — the same posture as the
/// featured-image DTO.
#[derive(Serialize)]
pub struct MediaSummary {
    pub id: u64,
    pub url: String,
    pub filename: String,
    pub alt: String,
    pub mime_type: String,
    pub width: u32,
    pub height: u32,
    pub byte_size: u64,
    pub uploaded_at: Option<i64>,
}

/// `GET /admin/api/media` query. `page` is 1-based.
#[derive(Deserialize)]
pub struct ListQuery {
    #[serde(default = "first_page")]
    pub page: usize,
    #[serde(default = "default_per_page")]
    pub per_page: usize,
    /// Case-insensitive filter on the filename and alt text.
    #[serde(default)]
    pub q: Option<String>,
}

fn first_page() -> usize {
    1
}

fn default_per_page() -> usize {
    DEFAULT_PER_PAGE
}

/// One page of the library. `total` counts every item matching the filter, so the
/// client can show "page 2 of 5" and stop paging at the end.
#[derive(Serialize)]
pub struct MediaPage {
    pub items: Vec<MediaSummary>,
    pub total: usize,
    pub page: usize,
    pub per_page: usize,
}

/// `GET /admin/api/media/{id}` body: the summary fields plus who uploaded it and
/// every place it is used.
#[derive(Serialize)]
pub struct MediaDetail {
    #[serde(flatten)]
    pub summary: MediaSummary,
    /// The uploader's display name, or `None` for an unattributed upload.
    pub uploaded_by: Option<String>,
    pub usage: Vec<MediaUse>,
    /// Old URL paths that `301` to this item (stored form, sorted).
    pub aliases: Vec<String>,
}

/// `PUT /admin/api/media/{id}/aliases` body: every old path the item should have.
#[derive(Deserialize)]
pub struct SetAliasesRequest {
    pub aliases: Vec<String>,
}

/// `PUT /admin/api/media/{id}` body. Only the alt text is editable for now.
#[derive(Deserialize)]
pub struct UpdateMediaRequest {
    pub alt: String,
}

/// A multipart read failure as an [`AdminError`]. axum enforces the route's body
/// limit while the body streams, so an upload past it fails HERE, as a read
/// error; it must read as "too large", never as a malformed or corrupt file.
fn multipart_error(context: &str, e: MultipartError) -> AdminError {
    if e.status() == StatusCode::PAYLOAD_TOO_LARGE {
        AdminError::BadRequest(format!("image is too large (max {MAX_UPLOAD_BYTES} bytes)"))
    } else {
        AdminError::BadRequest(format!("{context}: {e}"))
    }
}

/// `POST /admin/api/media` — read the multipart body (`file`, required; `alt`,
/// optional; field order free, unknown fields ignored), then [`service::upload`].
/// Extractor order matters: `State` + `AuthedUser` (both `FromRequestParts`) precede the
/// body-consuming `Multipart`. A caller without `UploadMedia` is refused before the
/// body is read.
pub async fn upload(
    State(state): State<AppState>,
    who: AuthedUser,
    mut multipart: Multipart,
) -> Result<Json<UploadResponse>, AdminError> {
    who.require(Capability::UploadMedia)?;

    let mut file_bytes: Option<Vec<u8>> = None;
    let mut filename = String::new();
    let mut alt = String::new();
    let mut aliases = Vec::new();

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
                // Refuse an oversized part as soon as it is read, whatever follows it
                // (a later, smaller `file` part must not stand in for it).
                // `service::upload` checks the size again for callers that don't come
                // through multipart.
                if data.len() > MAX_UPLOAD_BYTES {
                    return Err(AdminError::BadRequest(format!(
                        "image is too large ({} bytes; max {MAX_UPLOAD_BYTES})",
                        data.len()
                    )));
                }
                file_bytes = Some(data.to_vec());
            }
            Some("alt") => {
                alt = field
                    .text()
                    .await
                    .map_err(|e| multipart_error("reading alt text", e))?;
            }
            Some("alias") => {
                aliases.push(
                    field
                        .text()
                        .await
                        .map_err(|e| multipart_error("reading an alias", e))?,
                );
            }
            // Ignore any other fields rather than failing (forward-compatible).
            _ => {}
        }
    }

    let bytes =
        file_bytes.ok_or_else(|| AdminError::BadRequest("no file was uploaded".to_owned()))?;
    let input = UploadInput {
        bytes,
        filename,
        alt,
        aliases,
    };
    service::upload(&state, &who, input).await.map(Json)
}

/// `GET /admin/api/media` — see [`service::list`].
pub async fn list(
    State(state): State<AppState>,
    who: AuthedUser,
    Query(query): Query<ListQuery>,
) -> Result<Json<MediaPage>, AdminError> {
    service::list(&state, &who, query).await.map(Json)
}

/// `GET /admin/api/media/{id}` — see [`service::get`].
pub async fn get(
    State(state): State<AppState>,
    who: AuthedUser,
    Path(id): Path<u64>,
) -> Result<Json<MediaDetail>, AdminError> {
    service::get(&state, &who, id).await.map(Json)
}

/// `PUT /admin/api/media/{id}` — see [`service::set_alt`].
pub async fn update(
    State(state): State<AppState>,
    who: AuthedUser,
    Path(id): Path<u64>,
    AdminJson(body): AdminJson<UpdateMediaRequest>,
) -> Result<Json<MediaDetail>, AdminError> {
    service::set_alt(&state, &who, id, &body.alt)
        .await
        .map(Json)
}

/// `PUT /admin/api/media/{id}/aliases` — see [`service::set_aliases`].
pub async fn set_aliases(
    State(state): State<AppState>,
    who: AuthedUser,
    Path(id): Path<u64>,
    AdminJson(body): AdminJson<SetAliasesRequest>,
) -> Result<Json<MediaDetail>, AdminError> {
    service::set_aliases(&state, &who, id, &body.aliases)
        .await
        .map(Json)
}

/// `DELETE /admin/api/media/{id}` — see [`service::delete`]. 204 on success.
pub async fn delete(
    State(state): State<AppState>,
    who: AuthedUser,
    Path(id): Path<u64>,
) -> Result<StatusCode, AdminError> {
    service::delete(&state, &who, id).await?;
    Ok(StatusCode::NO_CONTENT)
}
