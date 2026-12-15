//! The media image pipeline: read an uploaded original safely and make its downscaled
//! responsive variants.
//!
//! Which widths an original gets, and where they are stored and served, is decided by
//! `ferropress_core::media_variants`; this crate only turns bytes into bytes. It is pure
//! and synchronous (CPU-bound work: callers run it on a blocking thread and bound how many
//! run at once).
//!
//! # Untrusted input
//!
//! Every original was uploaded by someone, so decoding is bounded before any pixel is
//! allocated:
//!   * the declared canvas is checked against [`MAX_DIMENSION`] per side and
//!     [`MAX_VARIANT_SOURCE_PIXELS`] in all, so a small file declaring a vast canvas (a
//!     decompression bomb) is refused from its header;
//!   * the decoder runs under `image`'s [`Limits`](image::Limits), whose allocation cap
//!     ([`MAX_DECODE_ALLOC`]) covers the largest accepted canvas and nothing more;
//!   * the format is sniffed from the bytes, never taken from a file name or a type the
//!     uploader declared, and only the formats Ferropress accepts are compiled in.
//!
//! # What a variant is
//!
//! The original as it is meant to be seen (its EXIF orientation applied), scaled with a
//! Lanczos-3 filter to the requested width with its aspect ratio kept, then encoded
//! afresh: JPEG for an opaque image, lossless WebP for one with real transparency. Nothing
//! of the original's metadata is copied (no EXIF, so no camera serial or GPS position)
//! except its ICC colour profile, which says what its colours mean: dropping it would
//! shift the colours of a wide-gamut photo.

mod decode;
mod encode;

pub use ferropress_core::MAX_VARIANT_SOURCE_PIXELS;

pub use decode::{MAX_DECODE_ALLOC, MAX_DIMENSION, Probe, probe};

/// A downscaled copy of an original, encoded and ready to store.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Variant {
    /// Its width in pixels: the width it was asked for.
    pub width: u32,
    /// Its height in pixels: the original's aspect ratio at [`width`](Self::width).
    pub height: u32,
    /// The encoded bytes.
    pub bytes: Vec<u8>,
    /// Their media type: `image/jpeg`, `image/webp`, or `image/png` for a transparent variant
    /// too tall for WebP.
    pub mime: &'static str,
}

/// Why an original yields no variants. All of them are a property of the bytes, so the
/// same bytes fail the same way every time.
#[derive(Debug, thiserror::Error)]
pub enum ImagingError {
    /// Not a format the pipeline reads.
    #[error("not an image format the pipeline reads")]
    Unsupported,
    /// An animation (animated PNG or WebP): a still copy would lose it.
    #[error("the image is animated")]
    Animated,
    /// The declared canvas is larger than the pipeline decodes, or decoding it would take
    /// more memory than [`MAX_DECODE_ALLOC`].
    #[error("the image is too large to decode")]
    TooLarge,
    /// The bytes don't decode (truncated or corrupt).
    #[error("the image does not decode: {0}")]
    Decode(String),
    /// A variant could not be scaled or encoded.
    #[error("a variant could not be made: {0}")]
    Encode(String),
}

/// Make the variants of `original` at each of `widths`, in the order given.
///
/// Decodes the original once (bounded as the crate docs say) and scales each variant from
/// the full-resolution image. A width that is not narrower than the original is a caller
/// bug (the ladder never upscales) and is refused rather than upscaled.
pub fn make_variants(original: &[u8], widths: &[u32]) -> Result<Vec<Variant>, ImagingError> {
    let decoded = decode::decode(original)?;
    widths
        .iter()
        .map(|&width| encode::variant(&decoded, width))
        .collect()
}

#[cfg(any(test, feature = "fixtures"))]
pub mod fixtures;
#[cfg(test)]
mod tests;
