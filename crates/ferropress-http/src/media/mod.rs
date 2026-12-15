//! Public media serving — `GET /media/{token}` streams a `Media` original's bytes, and
//! `GET /media/{token}.{width}w` one of its downscaled variants
//! ([`ferropress_core::media_variants`], made by [`variants`]).
//!
//! This is the read counterpart of the admin upload endpoint ([`admin::media`]) and
//! of the serve-layer `data-media-id` → `src` rewrite: the rewrite turns an image
//! block into `<img src="/media/{id}">`, and THIS handler resolves that id back to
//! bytes.
//!
//! Two deliberate placements (both flagged as reserved in `lib.rs`'s router doc):
//!   * **Un-authenticated** — public pages embed images, so there is no `AuthedUser`
//!     extractor here (unlike every admin route). Media is world-readable by id.
//!   * **In the main `router()`, not `admin::api_routes()`** — it must serve on a
//!     public-only deployment (`AppState.admin == None`) too.
//!
//! Bytes are read through the [`BlobStore`](ferropress_core::ports::BlobStore) port —
//! the single source of content bytes — never `ServeDir`.
//!
//! ## Variants
//!
//! A stored variant is served straight from the blob store (one read, no store query).
//! One not stored yet is made on the spot ([`MediaVariants::ensure`]) and then served, so a
//! page listing variants never shows a broken image while they are being filled in. A
//! variant URL of an item that has no such variant (one marked as yielding none, or a
//! width its original turned out too narrow for) is answered with the original, under a
//! short cache rather than the year-long one: that answer is a fallback, not the variant.
//!
//! ## Access model (conscious MVP decision — a documented limitation, not an oversight)
//!
//! A media original is **public and addressable by its (sequential) object id**, with
//! NO per-post visibility gate: the `Media` entity carries no status, and this handler
//! never consults the block tree of any post that embeds it. This is the same
//! capability-URL model mainstream CMSes use (WordPress serves `/wp-content/uploads/…`
//! with no per-post access control), and it is what keeps the pipeline clean: the
//! id-in-URL is what lets the serve-layer rewrite and the editor bridge stay DB-free
//! (no id→URL manifest, no store lookup per rendered image).
//!
//! Two accepted consequences: (1) an image uploaded into a still-unpublished DRAFT is
//! fetchable by anyone who knows/guesses its URL the instant upload returns; and
//! (2) because ids are small and sequential, `/media/1,2,3,…` is **enumerable**.
//! Hardening (unguessable blob-derived / signed URLs, or serving only media reachable
//! from PUBLISHED content) is a deliberate follow-up: it unravels the DB-free design
//! above, so it is a separate slice rather than something bolted on here. Do not embed
//! a genuine secret in an image and rely on the draft being private.

use axum::extract::{Path, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};

use ferropress_core::error::CoreError;
use ferropress_core::ports::BlobKey;
use ferropress_core::value::Value;
use ferropress_core::{media_variant_key, parse_media_variant};

use crate::AppState;

pub mod sweep;
pub mod variants;

pub use sweep::SweepReport;
pub use variants::{Ensured, MediaVariants};

/// The cache policy of bytes a media URL will always answer with: a media uuid's original
/// never changes (a new upload is a new uuid), and neither does a width's variant of it.
const IMMUTABLE: &str = "public, max-age=31536000, immutable";

/// The cache policy of a variant URL answered with the original instead: right for now,
/// but not the variant's own bytes, so not cached as if it were.
const FALLBACK: &str = "public, max-age=3600";

/// Bytes to answer a media URL with.
struct Served {
    bytes: Vec<u8>,
    mime: String,
    cache: &'static str,
}

/// `GET /media/{segment}` — a media original (`{token}`) or one of its variants
/// (`{token}.{width}w`), with its `Content-Type`.
///
/// `token` is the `Media.uuid` (unguessable, so URLs aren't enumerable). A malformed
/// segment, a missing `Media` row, a row without a `blob_key`, or missing blob bytes all
/// map to 404 (a URL that resolves to nothing is "not found", not an error). A genuine
/// backend fault is logged and returned as a generic 500.
pub async fn serve(State(state): State<AppState>, Path(segment): Path<String>) -> Response {
    let served = match parse_media_variant(&segment) {
        None => Ok(None),
        Some((token, None)) => original(&state, token, IMMUTABLE).await,
        Some((token, Some(width))) => variant(&state, token, width).await,
    };
    match served {
        Ok(Some(Served { bytes, mime, cache })) => (
            StatusCode::OK,
            [
                (header::CONTENT_TYPE, mime),
                (header::CACHE_CONTROL, cache.to_owned()),
            ],
            bytes,
        )
            .into_response(),
        // A browser that opens a dead media link gets the site's not-found page, like any
        // other public miss.
        Ok(None) => {
            crate::error_pages::page_not_found(
                &state,
                &format!("{}{segment}", ferropress_core::MEDIA_URL_PREFIX),
            )
            .await
        }
        Err(e) => {
            // Log the real cause; return a generic body so internals never leak.
            tracing::error!(media = %segment, error = %e, "media serve failed");
            crate::error_pages::page_server_error(&state)
        }
    }
}

/// The original of the media item `token`, or `None` if it names nothing.
async fn original(
    state: &AppState,
    token: &str,
    cache: &'static str,
) -> Result<Option<Served>, CoreError> {
    let Some(obj) = state.media_variants.find(token).await? else {
        return Ok(None);
    };
    let blob_key = match obj.get("blob_key") {
        Some(Value::String(s)) if !s.is_empty() => s.clone(),
        // A media row with no usable blob key is unserveable → 404, not a 500.
        _ => return Ok(None),
    };
    let mime = match obj.get("mime_type") {
        Some(Value::String(s)) if !s.is_empty() => s.clone(),
        _ => "application/octet-stream".to_owned(),
    };
    match state.blobs.get(&BlobKey(blob_key)).await {
        Ok(bytes) => Ok(Some(Served { bytes, mime, cache })),
        // The row references bytes that aren't in the blob store (evicted / never
        // written) → nothing to serve.
        Err(CoreError::NotFound { .. }) => Ok(None),
        Err(e) => Err(e),
    }
}

/// The `width` px variant of the media item `token`: stored, made now, or (when the item
/// has no such variant) its original under the [`FALLBACK`] cache. `None` if the token
/// names nothing.
async fn variant(state: &AppState, token: &str, width: u32) -> Result<Option<Served>, CoreError> {
    if let Some(served) = stored_variant(state, token, width).await? {
        return Ok(Some(served));
    }
    match state.media_variants.ensure(token).await? {
        Ensured::Missing => Ok(None),
        Ensured::Stored(widths) if widths.contains(&width) => {
            match stored_variant(state, token, width).await? {
                Some(served) => Ok(Some(served)),
                // Removed between the run and this read (the item was deleted meanwhile).
                None => original(state, token, FALLBACK).await,
            }
        }
        Ensured::Stored(_) | Ensured::None => original(state, token, FALLBACK).await,
    }
}

/// The stored `width` px variant of `token`, if there is one.
async fn stored_variant(
    state: &AppState,
    token: &str,
    width: u32,
) -> Result<Option<Served>, CoreError> {
    match state
        .blobs
        .get(&BlobKey(media_variant_key(token, width)))
        .await
    {
        Ok(bytes) => Ok(Some(Served {
            mime: variant_mime(&bytes).to_owned(),
            bytes,
            cache: IMMUTABLE,
        })),
        Err(CoreError::NotFound { .. }) => Ok(None),
        Err(e) => Err(e),
    }
}

/// The media type of a stored variant, read from its bytes (the pipeline writes JPEG or
/// WebP; the key doesn't say which).
fn variant_mime(bytes: &[u8]) -> &'static str {
    match imagesize::image_type(bytes) {
        Ok(imagesize::ImageType::Jpeg) => "image/jpeg",
        Ok(imagesize::ImageType::Webp) => "image/webp",
        Ok(imagesize::ImageType::Png) => "image/png",
        _ => "application/octet-stream",
    }
}
