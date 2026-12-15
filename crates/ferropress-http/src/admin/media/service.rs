//! The Media service: upload, browse, inspect, edit alt text, delete. Every rule and
//! write behind the admin media routes, callable by any admin surface (the HTTP
//! handlers in [`super`] and the MCP tools) with the caller's [`AuthedUser`]; the
//! capability and ownership checks live here, never in a handler.

use std::collections::HashMap;

use uuid::Uuid;

use ferropress_core::MEDIA_TYPE;
use ferropress_core::error::CoreError;
use ferropress_core::id_fence::delete_retiring_id;
use ferropress_core::media_url;
use ferropress_core::ports::BlobKey;
use ferropress_core::query::Edge;
use ferropress_core::role::Capability;
use ferropress_core::value::{FieldMap, Object, ObjectId, TypeName, Value, now_millis};

use super::super::media_holders::settle_uses_of;
use super::super::media_usage::{describe, usage_of};
use super::super::{AdminError, AuthedUser};
use super::aliases;
use super::image::{image_mime_ext, search_text, slugify_filename};
use super::{
    ListQuery, MAX_ALT_BYTES, MAX_IMAGE_DIMENSION, MAX_PER_PAGE, MAX_UPLOAD_BYTES, MediaDetail,
    MediaPage, MediaSummary, UploadResponse,
};
use crate::AppState;
use crate::fields::{datetime_field, str_field};

/// An image to store, as the caller supplied it. The type is never taken from the
/// caller: it is sniffed from `bytes`.
pub struct UploadInput {
    pub bytes: Vec<u8>,
    /// The original filename: display metadata only (never part of a storage key).
    pub filename: String,
    /// The accessibility text (may be empty).
    pub alt: String,
    /// Old URL paths the item is to answer for (`ferropress_core::media_aliases`); may be
    /// empty. Checked before anything is stored, and written with the item.
    pub aliases: Vec<String>,
}

/// Store an uploaded image: sniff its real type and size from the bytes, write the
/// original to the blob store, create the `Media` row and attribute it to `who`. Any
/// failure leaves neither an orphan row nor orphan bytes. Needs
/// [`Capability::UploadMedia`] (Author+), and [`Capability::ManageRedirects`] as well when
/// `aliases` is not empty: each old path is a public redirect.
pub async fn upload(
    state: &AppState,
    who: &AuthedUser,
    input: UploadInput,
) -> Result<UploadResponse, AdminError> {
    who.require(Capability::UploadMedia)?;
    if !input.aliases.is_empty() {
        who.require(Capability::ManageRedirects)?;
    }
    let UploadInput {
        bytes,
        filename,
        alt,
        aliases,
    } = input;
    if bytes.len() > MAX_UPLOAD_BYTES {
        return Err(AdminError::BadRequest(format!(
            "image is too large ({} bytes; max {MAX_UPLOAD_BYTES})",
            bytes.len()
        )));
    }
    if bytes.is_empty() {
        return Err(AdminError::BadRequest(
            "the uploaded file is empty".to_owned(),
        ));
    }
    if alt.len() > MAX_ALT_BYTES {
        return Err(AdminError::BadRequest(format!(
            "alt text is too long ({} bytes; max {MAX_ALT_BYTES})",
            alt.len()
        )));
    }

    // Sniff the REAL image type + dimensions from the bytes — never trust the client's
    // content-type. An unrecognized format, or a non-image, is rejected here.
    let kind = imagesize::image_type(&bytes)
        .map_err(|_| AdminError::BadRequest("not a recognized image".to_owned()))?;
    let (mime, ext) = image_mime_ext(&kind)
        .ok_or_else(|| AdminError::BadRequest("unsupported image format".to_owned()))?;
    let dims = imagesize::blob_size(&bytes)
        .map_err(|_| AdminError::BadRequest("could not read image dimensions".to_owned()))?;
    // Reject absurd DECLARED dimensions before conversion — a small file claiming a
    // giant canvas is a decompression bomb aimed at every public viewer's browser.
    // (Checked as usize so a value above u32::MAX can't wrap to a small stored dim.)
    if dims.width > MAX_IMAGE_DIMENSION || dims.height > MAX_IMAGE_DIMENSION {
        return Err(AdminError::BadRequest(format!(
            "image dimensions too large ({}x{}; max {MAX_IMAGE_DIMENSION} per side)",
            dims.width, dims.height
        )));
    }
    // Old paths are checked before anything is stored, so a bad one refuses the whole
    // upload cleanly. A clash that lands in between is caught by the write below.
    let alias_set = aliases::check_paths(state, None, &aliases, &HashMap::new()).await?;

    // The size the image is SHOWN at: a photo stored sideways with an EXIF "rotate" tag
    // is recorded upright, as browsers display it (and as its `srcset` widths are measured).
    // A format the image pipeline doesn't read (GIF) has no orientation: its stored size.
    // Safe casts: both are now ≤ MAX_IMAGE_DIMENSION, well within u32.
    let (width, height) = match ferropress_imaging::probe(&bytes) {
        Ok(upright) => (upright.width, upright.height),
        Err(_) => (dims.width as u32, dims.height as u32),
    };
    let byte_size = bytes.len() as u64;

    // `uuid` and `blob_key` are both `@unique`; deriving the key from the fresh uuid
    // makes a collision impossible and keeps any hostile filename out of the path.
    let uuid = Uuid::now_v7().to_string();
    let blob_key = format!("media/{uuid}.{ext}");

    // Store the original bytes first. If the DB create below fails, we clean the blob
    // back up so a failure leaves neither an orphan row nor orphan bytes.
    state
        .blobs
        .put(&BlobKey(blob_key.clone()), bytes)
        .await
        .map_err(AdminError::from)?;

    let slug = slugify_filename(&filename).unwrap_or_else(|| uuid.clone());
    let plaintext = search_text(&alt, &filename);

    let now = now_millis();
    let mut fields: FieldMap = HashMap::new();
    fields.insert("uuid".to_owned(), Value::String(uuid.clone()));
    fields.insert("slug".to_owned(), Value::String(slug));
    fields.insert("filename".to_owned(), Value::String(filename));
    fields.insert("mime_type".to_owned(), Value::String(mime.to_owned()));
    fields.insert("byte_size".to_owned(), Value::U64(byte_size));
    fields.insert("width".to_owned(), Value::U32(width));
    fields.insert("height".to_owned(), Value::U32(height));
    fields.insert("alt_text".to_owned(), Value::String(alt));
    fields.insert("caption".to_owned(), Value::String(String::new()));
    fields.insert("description".to_owned(), Value::String(String::new()));
    fields.insert("blob_key".to_owned(), Value::String(blob_key.clone()));
    fields.insert("plaintext".to_owned(), Value::String(plaintext));
    // Focal point defaults to dead-center (art-direction crops adjust it later).
    fields.insert("focal_x".to_owned(), Value::F32(0.5));
    fields.insert("focal_y".to_owned(), Value::F32(0.5));
    fields.insert("created_at".to_owned(), Value::DateTime(now));
    fields.insert(
        "meta".to_owned(),
        Value::Json(serde_json::Value::Object(serde_json::Map::new())),
    );

    let id = match state
        .store
        .create(&TypeName::from(MEDIA_TYPE), fields)
        .await
    {
        Ok(id) => id,
        Err(e) => {
            // Roll the just-written blob back so the failed create leaves no orphan.
            if let Err(cleanup) = state.blobs.delete(&BlobKey(blob_key.clone())).await {
                tracing::error!(error = %cleanup, blob_key, "failed to clean up media blob after create failure");
            }
            return Err(e.into());
        }
    };

    // Attribute the upload to its uploader. `uploaded_by` is a to-one RELATION set via
    // the link API (not a scalar field), exactly like posts' `author`. On failure roll
    // back BOTH the row and the blob so there is no orphan.
    let edge = Edge {
        type_name: TypeName::from(MEDIA_TYPE),
        id,
        field: "uploaded_by".to_owned(),
    };
    let linked = state
        .store
        .link(&edge, who.id, FieldMap::new())
        .await
        .map_err(AdminError::from);
    // Then its old paths, if any were given.
    let written = match linked {
        Ok(()) if !alias_set.is_empty() => aliases::replace(state, id, &alias_set).await,
        other => other,
    };
    if let Err(e) = written {
        if let Err(rb) =
            delete_retiring_id(state.store.as_ref(), &TypeName::from(MEDIA_TYPE), id).await
        {
            tracing::error!(error = %rb, "failed to roll back media row after a failed upload");
        }
        if let Err(cleanup) = state.blobs.delete(&BlobKey(blob_key)).await {
            tracing::error!(error = %cleanup, "failed to clean up media blob after a failed upload");
        }
        return Err(e);
    }

    // Its responsive variants, in the background: the upload answers now, and a page that
    // asks for a variant before the run finishes has it made on the spot.
    state.media_variants.ensure_in_background(uuid.clone());

    Ok(UploadResponse {
        id: id.0,
        // The public URL is keyed by the unguessable uuid, NOT the sequential id.
        url: media_url(&uuid),
        width,
        height,
        mime_type: mime.to_owned(),
        aliases: alias_set,
    })
}

/// `GET /admin/api/media` — one page of the library this user may browse, newest
/// first (ties broken by id, newest first, so paging is stable). A page past the end
/// is empty, not an error.
///
/// Scans the `Media` table and sorts in Rust: v1 has no compound "ORDER BY
/// created_at DESC LIMIT" primitive, and the table is small next to posts.
pub async fn list(
    state: &AppState,
    who: &AuthedUser,
    query: ListQuery,
) -> Result<MediaPage, AdminError> {
    who.require(Capability::UploadMedia)?;
    if query.page == 0 {
        return Err(AdminError::BadRequest("page starts at 1".to_owned()));
    }
    if query.per_page == 0 || query.per_page > MAX_PER_PAGE {
        return Err(AdminError::BadRequest(format!(
            "per_page must be between 1 and {MAX_PER_PAGE}"
        )));
    }

    let objs = visible_media(state, who).await?;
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
    Ok(MediaPage {
        items,
        total,
        page: query.page,
        per_page: query.per_page,
    })
}

/// `GET /admin/api/media/{id}` — one item's details and where it is used.
pub async fn get(state: &AppState, who: &AuthedUser, id: u64) -> Result<MediaDetail, AdminError> {
    let obj = load_managed(state, who, ObjectId(id)).await?;
    detail(state, who, &obj).await
}

/// `PUT /admin/api/media/{id}` — set the alt text (and the search text derived from
/// it, as upload does). Returns the fresh detail.
///
/// Rendered pages need no regeneration: an image block carries its own alt text
/// (set when it was inserted), and the featured image renders without one.
pub async fn set_alt(
    state: &AppState,
    who: &AuthedUser,
    id: u64,
    alt: &str,
) -> Result<MediaDetail, AdminError> {
    let obj = load_managed(state, who, ObjectId(id)).await?;
    let alt = alt.trim().to_owned();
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
        Value::String(search_text(&alt, &filename)),
    );
    patch.insert("alt_text".to_owned(), Value::String(alt));
    state
        .store
        .update(&TypeName::from(MEDIA_TYPE), obj.id, patch)
        .await?;
    let fresh = state.store.get(&TypeName::from(MEDIA_TYPE), obj.id).await?;
    detail(state, who, &fresh).await
}

/// `PUT /admin/api/media/{id}/aliases` — make the item's old URL paths exactly `paths`
/// (an empty list removes them all). See [`aliases`] for what is refused. Each old path is
/// a public redirect, so this needs [`Capability::ManageRedirects`] (Administrator) on top
/// of managing the item. Returns the fresh detail.
pub async fn set_aliases(
    state: &AppState,
    who: &AuthedUser,
    id: u64,
    paths: &[String],
) -> Result<MediaDetail, AdminError> {
    who.require(Capability::ManageRedirects)?;
    let obj = load_managed(state, who, ObjectId(id)).await?;
    aliases::replace(state, obj.id, paths).await?;
    detail(state, who, &obj).await
}

/// `DELETE /admin/api/media/{id}` — delete the row, then its bytes and its variants. 409 (with every
/// use named) while anything still uses it. Its old URL paths go with it (the alias rows'
/// `media` relation cascades), so they answer the not-found page again.
///
/// The usage scan answers the common case with every use named, but it is the store that
/// decides: a featured image or avatar link is `@on_delete(deny)`, and every other use is
/// in the media usage index, which a save writes in the same transaction as the holder
/// (`media_holders`). So a save that starts using this image while it is being deleted
/// either commits first, and the delete is refused (409, the uses read again), or finds
/// the image gone and is refused itself; never both.
pub async fn delete(state: &AppState, who: &AuthedUser, id: u64) -> Result<(), AdminError> {
    let obj = load_managed(state, who, ObjectId(id)).await?;
    let uuid = str_field(&obj, "uuid").unwrap_or_default();
    let uses = usage_of(state, who, obj.id, &uuid).await?;
    if !uses.is_empty() {
        return Err(AdminError::Conflict(describe(&uses)));
    }

    // Retired, never reused: whatever still names this id (an MCP client, an open admin
    // tab) must not come to mean the next upload (`ferropress_core::id_fence`).
    match retire(state, obj.id).await {
        Err(CoreError::DeleteDenied { .. }) => {
            // A use landed after the scan above, or the index lists a use no holder makes
            // any more (what a plugin setting means changed since it was saved).
            let uses = usage_of(state, who, obj.id, &uuid).await?;
            if !uses.is_empty() {
                return Err(AdminError::Conflict(describe(&uses)));
            }
            settle_uses_of(state, obj.id).await?;
            match retire(state, obj.id).await {
                Err(CoreError::DeleteDenied { .. }) => {
                    return Err(AdminError::Conflict(
                        "this image was just put to use; reload to see where".to_owned(),
                    ));
                }
                other => other?,
            }
        }
        other => other?,
    }
    // The row is gone, so the bytes are unreachable either way; a failure to remove
    // them leaves orphan bytes (logged), not a broken library.
    if let Some(key) = str_field(&obj, "blob_key")
        && let Err(e) = state.blobs.delete(&BlobKey(key.clone())).await
    {
        tracing::error!(error = %e, blob_key = key, "media row deleted but its bytes were not");
    }
    if let Err(e) = state.media_variants.remove(&uuid).await {
        tracing::error!(error = %e, media_token = uuid, "media row deleted but its variants were not");
    }
    Ok(())
}

/// Delete media `id` behind an id fence (`ferropress_core::id_fence`).
async fn retire(state: &AppState, id: ObjectId) -> Result<(), CoreError> {
    delete_retiring_id(state.store.as_ref(), &TypeName::from(MEDIA_TYPE), id).await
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
        aliases: aliases::aliases_of(state, obj.id).await?,
    })
}

/// Project a `Media` object into a [`MediaSummary`]. The public URL is keyed by the
/// unguessable uuid; an object missing its uuid yields an empty `url` (it can't be
/// served) rather than erroring the whole listing.
pub(super) fn media_summary(obj: &Object) -> MediaSummary {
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
