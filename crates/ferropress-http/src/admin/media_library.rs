//! The media library — browse, inspect, edit and delete uploaded media. Upload
//! itself is [`super::media::upload`].
//!
//! | Route | Does |
//! |---|---|
//! | `GET /admin/api/media?page=&per_page=&q=` | one page of the library, newest first |
//! | `GET /admin/api/media/{id}` | one item's details + where it is used |
//! | `PUT /admin/api/media/{id}` | edit its alt text |
//! | `DELETE /admin/api/media/{id}` | delete it — refused (409) while it is used |
//!
//! ## Who may do what
//!
//! Every route needs [`Capability::UploadMedia`] (Author+), the bar for uploading.
//! Then authorship scopes it exactly like posts: Editor+ (`EditOthersContent`) sees
//! and manages the whole library; an Author sees and manages only what they
//! uploaded. Media with no `uploaded_by` (a CLI or legacy upload) belongs to no one,
//! so only Editor+ reach it. An Author asking for someone else's item gets 403, the
//! same answer the post routes give.
//!
//! ## Deleting media that is still used
//!
//! Refused with 409 naming each use ([`media_usage`](super::media_usage) explains
//! why a cascade would be wrong). The detail response carries the same list, so
//! the admin shows it before the author even tries.

use std::collections::HashMap;

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};

use ferropress_core::MEDIA_TYPE;
use ferropress_core::media_url;
use ferropress_core::ports::BlobKey;
use ferropress_core::query::Edge;
use ferropress_core::role::Capability;
use ferropress_core::value::{FieldMap, Object, ObjectId, TypeName, Value};

use super::media::MAX_ALT_BYTES;
use super::media_usage::{MediaUse, describe, usage_of};
use super::{AdminError, AdminJson, AuthedUser};
use crate::AppState;
use crate::fields::{datetime_field, str_field};

/// Items per page when the client doesn't say.
pub const DEFAULT_PER_PAGE: usize = 40;
/// The most items one page may hold.
pub const MAX_PER_PAGE: usize = 100;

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

/// `GET /admin/api/media` — one page of the library this user may browse, newest
/// first (ties broken by id, newest first, so paging is stable). A page past the end
/// is empty, not an error.
///
/// Scans the `Media` table and sorts in Rust: v1 has no compound "ORDER BY
/// created_at DESC LIMIT" primitive, and the table is small next to posts.
pub async fn list(
    State(state): State<AppState>,
    who: AuthedUser,
    Query(query): Query<ListQuery>,
) -> Result<Json<MediaPage>, AdminError> {
    who.require(Capability::UploadMedia)?;
    if query.page == 0 {
        return Err(AdminError::BadRequest("page starts at 1".to_owned()));
    }
    if query.per_page == 0 || query.per_page > MAX_PER_PAGE {
        return Err(AdminError::BadRequest(format!(
            "per_page must be between 1 and {MAX_PER_PAGE}"
        )));
    }

    let objs = visible_media(&state, &who).await?;
    let needle = query
        .q
        .as_deref()
        .map(str::trim)
        .filter(|q| !q.is_empty())
        .map(str::to_lowercase);
    let mut media: Vec<MediaSummary> = objs
        .iter()
        .map(media_summary)
        .filter(|m| needle.as_deref().is_none_or(|n| matches_filter(m, n)))
        .collect();
    // Newest first; untimed rows (which shouldn't exist — created_at is always set on
    // upload) sink to the bottom.
    media.sort_by_key(|m| std::cmp::Reverse((m.uploaded_at, m.id)));

    let total = media.len();
    let items = media
        .into_iter()
        .skip((query.page - 1).saturating_mul(query.per_page))
        .take(query.per_page)
        .collect();
    Ok(Json(MediaPage {
        items,
        total,
        page: query.page,
        per_page: query.per_page,
    }))
}

/// Whether a summary matches a lowercased filter.
fn matches_filter(m: &MediaSummary, needle: &str) -> bool {
    m.filename.to_lowercase().contains(needle) || m.alt.to_lowercase().contains(needle)
}

/// Every media row `who` may browse: all of it for Editor+, else their own uploads.
async fn visible_media(state: &AppState, who: &AuthedUser) -> Result<Vec<Object>, AdminError> {
    let ty = TypeName::from(MEDIA_TYPE);
    let objs: Vec<Object> = state.store.scan(&ty).await?;
    if who.can_edit_others() {
        return Ok(objs);
    }
    // `uploaded_by` has no `@inverse`, so ownership is ONE batched link read over the
    // scanned ids (not N+1), mirroring `posts::list`.
    let ids: Vec<ObjectId> = objs.iter().map(|o| o.id).collect();
    let uploaders = state.store.get_links_many(&ty, &ids, "uploaded_by").await?;
    Ok(objs
        .into_iter()
        .zip(uploaders)
        .filter(|(_, uploaders)| uploaders.contains(&who.id))
        .map(|(obj, _)| obj)
        .collect())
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
}

/// `GET /admin/api/media/{id}` — one item's details and where it is used.
pub async fn get(
    State(state): State<AppState>,
    who: AuthedUser,
    Path(id): Path<u64>,
) -> Result<Json<MediaDetail>, AdminError> {
    let obj = load_managed(&state, &who, ObjectId(id)).await?;
    Ok(Json(detail(&state, &who, &obj).await?))
}

/// `PUT /admin/api/media/{id}` body. Only the alt text is editable for now.
#[derive(Deserialize)]
pub struct UpdateMediaRequest {
    pub alt: String,
}

/// `PUT /admin/api/media/{id}` — set the alt text (and the search text derived from
/// it, as upload does). Returns the fresh detail.
///
/// Rendered pages need no regeneration: an image block carries its own alt text
/// (set when it was inserted), and the featured image renders without one.
pub async fn update(
    State(state): State<AppState>,
    who: AuthedUser,
    Path(id): Path<u64>,
    AdminJson(body): AdminJson<UpdateMediaRequest>,
) -> Result<Json<MediaDetail>, AdminError> {
    let obj = load_managed(&state, &who, ObjectId(id)).await?;
    let alt = body.alt.trim().to_owned();
    if alt.len() > MAX_ALT_BYTES {
        return Err(AdminError::BadRequest(format!(
            "alt text is too long ({} bytes; max {MAX_ALT_BYTES})",
            alt.len()
        ))
        .on_field("alt"));
    }
    let filename = str_field(&obj, "filename").unwrap_or_default();
    let mut patch: FieldMap = HashMap::new();
    patch.insert(
        "plaintext".to_owned(),
        Value::String(super::media::search_text(&alt, &filename)),
    );
    patch.insert("alt_text".to_owned(), Value::String(alt));
    state
        .store
        .update(&TypeName::from(MEDIA_TYPE), obj.id, patch)
        .await?;
    let fresh = state.store.get(&TypeName::from(MEDIA_TYPE), obj.id).await?;
    Ok(Json(detail(&state, &who, &fresh).await?))
}

/// `DELETE /admin/api/media/{id}` — delete the row, then its bytes. 409 (with every
/// use named) while anything still uses it.
///
/// The usage check and the delete are two steps, so a post saved in between with
/// this image as its featured image would lose it to the store's cascade without
/// a re-render (and one saved with it as an inline image block would render a
/// broken `<img>`). That window is one request wide and needs an author to pick an
/// image someone else is deleting at that moment; closing it needs a store-level
/// `@on_delete(deny)` on `featured_media`, a schema change of its own.
pub async fn delete(
    State(state): State<AppState>,
    who: AuthedUser,
    Path(id): Path<u64>,
) -> Result<StatusCode, AdminError> {
    let obj = load_managed(&state, &who, ObjectId(id)).await?;
    let uuid = str_field(&obj, "uuid").unwrap_or_default();
    let uses = usage_of(&state, &who, obj.id, &uuid).await?;
    if !uses.is_empty() {
        return Err(AdminError::Conflict(describe(&uses)));
    }

    state
        .store
        .delete(&TypeName::from(MEDIA_TYPE), obj.id)
        .await?;
    // The row is gone, so the bytes are unreachable either way; a failure to remove
    // them leaves orphan bytes (logged), not a broken library.
    if let Some(key) = str_field(&obj, "blob_key")
        && let Err(e) = state.blobs.delete(&BlobKey(key.clone())).await
    {
        tracing::error!(error = %e, blob_key = key, "media row deleted but its bytes were not");
    }
    Ok(StatusCode::NO_CONTENT)
}

/// Load media `id` for a caller who means to manage it: `UploadMedia` first, then
/// 404 if it doesn't exist, then 403 unless they may manage it (Editor+, or its
/// uploader).
async fn load_managed(
    state: &AppState,
    who: &AuthedUser,
    id: ObjectId,
) -> Result<Object, AdminError> {
    who.require(Capability::UploadMedia)?;
    let obj = state.store.get(&TypeName::from(MEDIA_TYPE), id).await?;
    if !who.can_edit_others() && uploader_of(state, id).await? != Some(who.id) {
        return Err(AdminError::Forbidden);
    }
    Ok(obj)
}

/// The `uploaded_by` link of media `id`, if any.
async fn uploader_of(state: &AppState, id: ObjectId) -> Result<Option<ObjectId>, AdminError> {
    let edge = Edge {
        type_name: TypeName::from(MEDIA_TYPE),
        id,
        field: "uploaded_by".to_owned(),
    };
    Ok(state
        .store
        .get_links(&edge)
        .await?
        .first()
        .map(|(user, _)| *user))
}

/// Assemble the detail response for `obj`.
async fn detail(
    state: &AppState,
    who: &AuthedUser,
    obj: &Object,
) -> Result<MediaDetail, AdminError> {
    let uploaded_by = match uploader_of(state, obj.id).await? {
        Some(user) => {
            let u = state
                .store
                .get(&TypeName::from(ferropress_core::USER_TYPE), user)
                .await?;
            str_field(&u, "display_name")
                .filter(|n| !n.trim().is_empty())
                .or_else(|| str_field(&u, "slug"))
        }
        None => None,
    };
    let uuid = str_field(obj, "uuid").unwrap_or_default();
    Ok(MediaDetail {
        summary: media_summary(obj),
        uploaded_by,
        usage: usage_of(state, who, obj.id, &uuid).await?,
    })
}

/// Project a `Media` object into a [`MediaSummary`]. The public URL is keyed by the
/// unguessable uuid; an object missing its uuid yields an empty `url` (it can't be
/// served) rather than erroring the whole listing.
fn media_summary(obj: &Object) -> MediaSummary {
    MediaSummary {
        id: obj.id.0,
        url: str_field(obj, "uuid")
            .map(|uuid| media_url(&uuid))
            .unwrap_or_default(),
        filename: str_field(obj, "filename").unwrap_or_default(),
        alt: str_field(obj, "alt_text").unwrap_or_default(),
        mime_type: str_field(obj, "mime_type").unwrap_or_default(),
        width: u32_field(obj, "width"),
        height: u32_field(obj, "height"),
        byte_size: match obj.get("byte_size") {
            Some(Value::U64(n)) => *n,
            _ => 0,
        },
        uploaded_at: datetime_field(obj, "created_at"),
    }
}

/// Read a `U32` field off an object (media dimensions), or `0` if absent / wrong type.
fn u32_field(obj: &Object, field: &str) -> u32 {
    match obj.get(field) {
        Some(Value::U32(n)) => *n,
        _ => 0,
    }
}
