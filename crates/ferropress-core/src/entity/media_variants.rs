//! Responsive variants of a media original: the fixed width ladder, their URLs, and the
//! `srcset` that lets a browser pick one.
//!
//! A media original is often far larger than the box it is shown in (a 4000 px photo in a
//! 150 px listing thumbnail). So every resizable original also has downscaled copies, one
//! per width of [`MEDIA_VARIANT_WIDTHS`] narrower than the original, generated once by the
//! server's image pipeline (`ferropress-imaging`, driven by `ferropress-http`) and kept in
//! the blob store. Pages list them in a `srcset`; the browser fetches the smallest one that
//! fills the box at its pixel density.
//!
//! This module is the single source of truth for which variants exist and where they live:
//! the pipeline generates exactly [`variant_widths`], the media route answers exactly
//! [`parse_media_variant`], and the serve layer lists exactly [`media_srcset`]. It is pure
//! (no I/O), so the renderer side stays DB-free apart from reading the `Media` row.
//!
//! **Immutability.** A variant URL names `(original, width)`. The original behind a media
//! uuid never changes (a new upload is a new uuid), and a width's variant is a function of
//! the original, so a variant URL's bytes never change meaning either, and the media
//! route's year-long `immutable` caching holds for variants as it does for originals.

use crate::value::{Object, Value};

use super::media::MEDIA_URL_PREFIX;

/// The widths, in pixels, of the downscaled copies of a resizable original. An original
/// gets one variant per width here that is narrower than it (never an upscale).
///
/// 320 covers a 150 px thumbnail on a 2× screen, 640 a half-column image or a 3×
/// thumbnail, 1024 a content column, and 1600 a content column on a 2× screen. Anything
/// wider is served the original itself, the `srcset`'s top candidate.
pub const MEDIA_VARIANT_WIDTHS: [u32; 4] = [320, 640, 1024, 1600];

/// The largest original, in pixels (width × height, as displayed), the pipeline decodes
/// for variants. A larger one gets none and is served as is: decoding it would take more
/// memory than one request should (`ferropress-imaging` sets its allocation limit to fit
/// this many RGBA pixels).
pub const MAX_VARIANT_SOURCE_PIXELS: u64 = 50_000_000;

/// The `Media.meta` key the pipeline sets to `true` on an original it found it cannot make
/// variants of: an animation, whose frames a still copy would lose; bytes that don't
/// decode; or an original no ladder width is narrower than, or over the pixel cap, as its
/// own header gives its size. Each is a property of the original, which never changes, so
/// the item is never read for variants again. It lists no `srcset` and is always served as
/// the original.
pub const MEDIA_META_NO_VARIANTS: &str = "no_variants";

/// The stored types the pipeline can decode and downscale. GIF is not among them: a GIF is
/// usually an animation, and a downscaled still would lose it.
const RESIZABLE_MIMES: [&str; 5] = [
    "image/jpeg",
    "image/png",
    "image/webp",
    "image/bmp",
    "image/tiff",
];

/// The stored types every browser displays, so the original itself can be a `srcset`
/// candidate. (A BMP or TIFF original is not: its variants are its only displayable form.)
const BROWSER_MIMES: [&str; 3] = ["image/jpeg", "image/png", "image/webp"];

/// What the `srcset` of a media item is built from: its displayed size and whether its
/// original is itself displayable. Read from a `Media` row by [`variant_source`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VariantSource {
    /// The original's width as displayed (EXIF orientation applied), in pixels.
    pub width: u32,
    /// The original's height as displayed, in pixels.
    pub height: u32,
    /// Whether browsers can display the original, so it can top the `srcset`.
    pub original_displayable: bool,
}

impl VariantSource {
    /// The widths of this item's variants, narrowest first: every [`MEDIA_VARIANT_WIDTHS`]
    /// width below the original's. Empty for an original too large to decode
    /// ([`MAX_VARIANT_SOURCE_PIXELS`]).
    pub fn widths(&self) -> Vec<u32> {
        variant_widths(self.width, self.height)
    }
}

/// Whether the pipeline can make variants of an original stored as `mime`.
pub fn is_resizable_mime(mime: &str) -> bool {
    RESIZABLE_MIMES.contains(&mime)
}

/// The variant widths of an original displayed at `width` × `height`: every
/// [`MEDIA_VARIANT_WIDTHS`] width narrower than it, or none if it is too large to decode
/// ([`MAX_VARIANT_SOURCE_PIXELS`]) or has no size on record.
pub fn variant_widths(width: u32, height: u32) -> Vec<u32> {
    let pixels = u64::from(width) * u64::from(height);
    if pixels == 0 || pixels > MAX_VARIANT_SOURCE_PIXELS {
        return Vec::new();
    }
    MEDIA_VARIANT_WIDTHS
        .iter()
        .copied()
        .filter(|w| *w < width)
        .collect()
}

/// The variant source of a `Media` row, or `None` if it has no variants: a type the
/// pipeline can't resize, no size on record, or [`MEDIA_META_NO_VARIANTS`] set.
pub fn variant_source(media: &Object) -> Option<VariantSource> {
    let mime = match media.get("mime_type") {
        Some(Value::String(s)) => s.as_str(),
        _ => return None,
    };
    if !is_resizable_mime(mime) || has_no_variants_mark(media) {
        return None;
    }
    let dim = |field: &str| match media.get(field) {
        Some(Value::U32(n)) => Some(*n),
        _ => None,
    };
    let (width, height) = (dim("width")?, dim("height")?);
    let source = VariantSource {
        width,
        height,
        original_displayable: BROWSER_MIMES.contains(&mime),
    };
    (!source.widths().is_empty()).then_some(source)
}

/// Whether a `Media` row carries the pipeline's [`MEDIA_META_NO_VARIANTS`] mark.
pub fn has_no_variants_mark(media: &Object) -> bool {
    media
        .get("meta")
        .and_then(Value::as_json)
        .and_then(|meta| meta.get(MEDIA_META_NO_VARIANTS))
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false)
}

/// The public URL of the `width` px variant of the media item `token`:
/// `"/media/{token}.{width}w"`. One path segment, so the media route answers it beside the
/// original (`"/media/{token}"`); the inverse is [`parse_media_variant`].
pub fn media_variant_url(token: &str, width: u32) -> String {
    format!("{MEDIA_URL_PREFIX}{token}.{width}w")
}

/// Split a media route segment into `(token, Some(width))` for a variant
/// (`"{token}.{width}w"`, with `width` one of [`MEDIA_VARIANT_WIDTHS`]) or
/// `(token, None)` for the original. `None` for anything else: a variant suffix naming a
/// width that is not on the ladder is not a URL this server ever made.
pub fn parse_media_variant(segment: &str) -> Option<(&str, Option<u32>)> {
    let (token, width) = match segment.split_once('.') {
        None => (segment, None),
        Some((token, suffix)) => {
            let digits = suffix.strip_suffix('w')?;
            // Only the canonical spelling: no sign, no leading zero, ASCII digits only.
            if digits.is_empty()
                || digits.starts_with('0')
                || !digits.bytes().all(|b| b.is_ascii_digit())
            {
                return None;
            }
            let width: u32 = digits.parse().ok()?;
            if !MEDIA_VARIANT_WIDTHS.contains(&width) {
                return None;
            }
            (token, Some(width))
        }
    };
    super::media::is_media_token(token).then_some((token, width))
}

/// The `srcset` of the media item `token`: each variant as `"{url} {width}w"`, narrowest
/// first, then the original at its own width when browsers can display it. `None` when the
/// item has no variants (then a plain `src` is all there is).
pub fn media_srcset(token: &str, source: &VariantSource) -> Option<String> {
    let widths = source.widths();
    if widths.is_empty() {
        return None;
    }
    let mut candidates: Vec<String> = widths
        .iter()
        .map(|w| format!("{} {w}w", media_variant_url(token, *w)))
        .collect();
    if source.original_displayable {
        candidates.push(format!("{MEDIA_URL_PREFIX}{token} {}w", source.width));
    }
    Some(candidates.join(", "))
}

/// The blob-store subtree holding the variants of the media item `token`. Disjoint from
/// the originals' keys (`media/{uuid}.{ext}` leaves), so a media item's variants can be
/// listed or removed as one subtree.
pub fn media_variant_prefix(token: &str) -> String {
    format!("media-variants/{token}")
}

/// The blob key of the `width` px variant of the media item `token`.
pub fn media_variant_key(token: &str, width: u32) -> String {
    format!("{}/{width}w", media_variant_prefix(token))
}

#[cfg(test)]
#[path = "media_variants_tests.rs"]
mod tests;
