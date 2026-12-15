//! Reading an original: sniff its format, bound it, decode it upright.

use std::io::Cursor;

use image::codecs::png::PngDecoder;
use image::codecs::webp::WebPDecoder;
use image::metadata::Orientation;
use image::{DynamicImage, ImageDecoder, ImageError, ImageFormat, ImageReader, Limits};

use crate::{ImagingError, MAX_VARIANT_SOURCE_PIXELS};

/// The longest side, in pixels, the pipeline decodes: the same bound the upload endpoint
/// puts on a declared canvas.
pub const MAX_DIMENSION: u32 = 20_000;

/// The most memory one decode may allocate: the largest accepted canvas
/// ([`MAX_VARIANT_SOURCE_PIXELS`]) as 8-bit RGBA, plus room for the decoder's own buffers.
/// A deeper image (16 bits per channel) at that size is over it and gets no variants: its
/// pixel buffer is reserved against this before it is allocated.
pub const MAX_DECODE_ALLOC: u64 = MAX_VARIANT_SOURCE_PIXELS * 4 + 64 * 1024 * 1024;

/// What an original's header says, read without decoding its pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Probe {
    /// Its width as displayed (EXIF orientation applied), in pixels.
    pub width: u32,
    /// Its height as displayed, in pixels.
    pub height: u32,
    /// Whether it is an animation (animated PNG or WebP), which gets no variants.
    pub animated: bool,
}

/// An original decoded upright and in its variants' pixel layout
/// ([`normalize`](crate::encode::normalize)), with the colour profile they carry on.
pub(crate) struct Decoded {
    pub(crate) image: DynamicImage,
    pub(crate) icc: Option<Vec<u8>>,
}

/// Read an original's displayed size and whether it is animated, from its header alone.
pub fn probe(bytes: &[u8]) -> Result<Probe, ImagingError> {
    let reader = reader(bytes)?;
    let animated = is_animated(bytes, reader.format())?;
    let mut decoder = reader.into_decoder().map_err(decode_error)?;
    let (width, height) = decoder.dimensions();
    let (width, height) = upright(width, height, orientation(&mut decoder));
    Ok(Probe {
        width,
        height,
        animated,
    })
}

/// Decode an original upright, refusing an animation and anything over the bounds in the
/// crate docs before its pixels are allocated.
pub(crate) fn decode(bytes: &[u8]) -> Result<Decoded, ImagingError> {
    let reader = reader(bytes)?;
    if is_animated(bytes, reader.format())? {
        return Err(ImagingError::Animated);
    }
    let mut decoder = reader.into_decoder().map_err(decode_error)?;
    let (width, height) = decoder.dimensions();
    if width > MAX_DIMENSION
        || height > MAX_DIMENSION
        || u64::from(width) * u64::from(height) > MAX_VARIANT_SOURCE_PIXELS
    {
        return Err(ImagingError::TooLarge);
    }
    let orientation = orientation(&mut decoder);
    // A profile that can't be read is left out, as if there were none: the variant is then
    // read as sRGB, which is what most profiles are. So is one for another colour model
    // (a greyscale or CMYK original), as the variant's pixels are RGB.
    let icc = decoder
        .icc_profile()
        .ok()
        .flatten()
        .filter(|profile| describes_rgb(profile));
    // The pixel buffer `from_decoder` allocates is `total_bytes`, which depends on the bit
    // depth as well as the pixel count (a 16-bit RGBA canvas is twice an 8-bit one). The
    // limits handed to the decoder bound only its own allocations, so reserve the buffer
    // against them first, as `ImageReader::decode` does, and give the decoder what is left.
    let mut limits = limits();
    limits
        .reserve(decoder.total_bytes())
        .map_err(|_| ImagingError::TooLarge)?;
    decoder.set_limits(limits).map_err(decode_error)?;
    let mut image = DynamicImage::from_decoder(decoder).map_err(decode_error)?;
    image.apply_orientation(orientation);
    Ok(Decoded {
        image: crate::encode::normalize(image),
        icc,
    })
}

/// Whether an ICC profile describes RGB pixels: its header's data colour space (bytes 16-19)
/// is `RGB `.
fn describes_rgb(profile: &[u8]) -> bool {
    profile.get(16..20) == Some(b"RGB ".as_slice())
}

/// A reader over `bytes` whose format is sniffed from them and is one the pipeline reads,
/// with the decode limits set.
fn reader(bytes: &[u8]) -> Result<ImageReader<Cursor<&[u8]>>, ImagingError> {
    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|e| ImagingError::Decode(e.to_string()))?;
    match reader.format() {
        Some(
            ImageFormat::Jpeg
            | ImageFormat::Png
            | ImageFormat::WebP
            | ImageFormat::Bmp
            | ImageFormat::Tiff,
        ) => {}
        _ => return Err(ImagingError::Unsupported),
    }
    reader.limits(limits());
    Ok(reader)
}

/// The decoder limits: [`MAX_DIMENSION`] per side, [`MAX_DECODE_ALLOC`] in all.
fn limits() -> Limits {
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_DIMENSION);
    limits.max_image_height = Some(MAX_DIMENSION);
    limits.max_alloc = Some(MAX_DECODE_ALLOC);
    limits
}

/// Whether the original is an animated PNG or WebP (the formats that can be; a JPEG, BMP or
/// TIFF never is). Reads the header only.
fn is_animated(bytes: &[u8], format: Option<ImageFormat>) -> Result<bool, ImagingError> {
    match format {
        Some(ImageFormat::Png) => PngDecoder::with_limits(Cursor::new(bytes), limits())
            .and_then(|d| d.is_apng())
            .map_err(decode_error),
        Some(ImageFormat::WebP) => WebPDecoder::new(Cursor::new(bytes))
            .map(|d| d.has_animation())
            .map_err(decode_error),
        _ => Ok(false),
    }
}

/// The orientation the original asks to be shown in; none when its metadata says nothing
/// or can't be read (it is then shown as stored, as browsers do).
fn orientation(decoder: &mut impl ImageDecoder) -> Orientation {
    decoder.orientation().unwrap_or(Orientation::NoTransforms)
}

/// The displayed size of a `width` × `height` canvas shown in `orientation`: a quarter
/// turn swaps the sides.
fn upright(width: u32, height: u32, orientation: Orientation) -> (u32, u32) {
    match orientation {
        Orientation::Rotate90
        | Orientation::Rotate270
        | Orientation::Rotate90FlipH
        | Orientation::Rotate270FlipH => (height, width),
        Orientation::NoTransforms
        | Orientation::Rotate180
        | Orientation::FlipHorizontal
        | Orientation::FlipVertical => (width, height),
    }
}

/// An `image` failure as the pipeline reports it: a format or feature it doesn't read is
/// unsupported, a canvas over the decoder's limits is too large, anything else is bytes
/// that don't decode.
fn decode_error(e: ImageError) -> ImagingError {
    match e {
        ImageError::Unsupported(_) => ImagingError::Unsupported,
        ImageError::Limits(_) => ImagingError::TooLarge,
        other => ImagingError::Decode(other.to_string()),
    }
}
