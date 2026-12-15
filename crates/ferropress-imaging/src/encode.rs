//! Making one variant: scale the decoded original, then encode it afresh.

use fast_image_resize::{ResizeOptions, Resizer};
use image::codecs::png::PngEncoder;
use image::codecs::webp::WebPEncoder;
use image::{DynamicImage, ExtendedColorType, GenericImageView, ImageEncoder};
use jpeg_encoder::{ColorType, Encoder as JpegEncoder, SamplingFactor};

use crate::decode::Decoded;
use crate::{ImagingError, Variant};

/// The JPEG quality of an opaque variant: visually indistinguishable from the original at
/// the sizes variants are shown, at a fraction of its bytes. Encoded progressive, with
/// 4:2:0 chroma subsampling (as cameras and every web image tool write photos) and Huffman
/// tables optimized for the picture.
pub(crate) const JPEG_QUALITY: u8 = 80;

/// The longest side a WebP image can have.
const MAX_WEBP_SIDE: u32 = 16_383;

/// Scale `decoded` to `width` (aspect ratio kept) and encode it: JPEG when it is opaque,
/// lossless WebP when any pixel is see-through (PNG if it is too tall for WebP).
pub(crate) fn variant(decoded: &Decoded, width: u32) -> Result<Variant, ImagingError> {
    let (src_width, src_height) = decoded.image.dimensions();
    if width == 0 || width >= src_width {
        return Err(ImagingError::Encode(format!(
            "a {width} px variant of a {src_width} px original would not be a downscale"
        )));
    }
    let height = scaled_height(src_width, src_height, width);
    // `decoded.image` is already in the 8-bit layout its encoder takes ([`normalize`]).
    let transparent = decoded.image.color().has_alpha();
    let mut scaled = DynamicImage::new(width, height, decoded.image.color());
    Resizer::new()
        .resize(&decoded.image, &mut scaled, &ResizeOptions::new())
        .map_err(|e| ImagingError::Encode(e.to_string()))?;

    let mut bytes = Vec::new();
    let mime = if transparent {
        if width.max(height) <= MAX_WEBP_SIDE {
            let mut encoder = WebPEncoder::new_lossless(&mut bytes);
            set_profile(&mut encoder, decoded.icc.as_ref());
            encoder
                .write_image(scaled.as_bytes(), width, height, ExtendedColorType::Rgba8)
                .map_err(|e| ImagingError::Encode(e.to_string()))?;
            "image/webp"
        } else {
            // Taller than WebP can be (a narrow strip of a picture): PNG, as lossless.
            let mut encoder = PngEncoder::new(&mut bytes);
            set_profile(&mut encoder, decoded.icc.as_ref());
            encoder
                .write_image(scaled.as_bytes(), width, height, ExtendedColorType::Rgba8)
                .map_err(|e| ImagingError::Encode(e.to_string()))?;
            "image/png"
        }
    } else {
        jpeg(
            &mut bytes,
            scaled.as_bytes(),
            width,
            height,
            decoded.icc.as_deref(),
        )?;
        "image/jpeg"
    };
    Ok(Variant {
        width,
        height,
        bytes,
        mime,
    })
}

/// The height of a `width` px copy of a `src_width` × `src_height` original, rounded to
/// the nearest pixel and never below one.
pub(crate) fn scaled_height(src_width: u32, src_height: u32, width: u32) -> u32 {
    let (sw, sh, w) = (
        u64::from(src_width),
        u64::from(src_height),
        u64::from(width),
    );
    // `width < src_width`, so the result is at most `src_height` and fits a u32.
    ((sh * w + sw / 2) / sw).max(1) as u32
}

/// Put a decoded original in the layout its variants are scaled and encoded from: 8-bit
/// RGBA when any pixel is see-through (they become lossless WebP), else 8-bit RGB (they
/// become JPEG). Done once per original, not once per variant; free when the decoder
/// already produced that layout.
pub(crate) fn normalize(image: DynamicImage) -> DynamicImage {
    if has_transparency(&image) {
        DynamicImage::ImageRgba8(image.into_rgba8())
    } else {
        DynamicImage::ImageRgb8(image.into_rgb8())
    }
}

/// Whether any pixel is less than fully opaque. An alpha channel every pixel of which is
/// opaque (common in PNG exports) is no transparency, so that image becomes a JPEG.
fn has_transparency(image: &DynamicImage) -> bool {
    if !image.color().has_alpha() {
        return false;
    }
    match image {
        DynamicImage::ImageRgba8(buf) => buf.pixels().any(|p| p.0[3] < u8::MAX),
        DynamicImage::ImageLumaA8(buf) => buf.pixels().any(|p| p.0[1] < u8::MAX),
        DynamicImage::ImageRgba16(buf) => buf.pixels().any(|p| p.0[3] < u16::MAX),
        DynamicImage::ImageLumaA16(buf) => buf.pixels().any(|p| p.0[1] < u16::MAX),
        DynamicImage::ImageRgba32F(buf) => buf.pixels().any(|p| p.0[3] < 1.0),
        // A layout this match doesn't name: keep the alpha, the lossless choice.
        _ => true,
    }
}

/// Encode 8-bit RGB `pixels` as an opaque variant's JPEG into `out`, with the original's
/// colour profile.
fn jpeg(
    out: &mut Vec<u8>,
    pixels: &[u8],
    width: u32,
    height: u32,
    icc: Option<&[u8]>,
) -> Result<(), ImagingError> {
    // A variant is at most 1600 px wide and at most as tall as its original, whose sides the
    // decoder caps at 20000 px: both fit JPEG's 16-bit sides.
    let side = |n: u32| {
        u16::try_from(n)
            .map_err(|_| ImagingError::Encode(format!("{n} px is too large for a JPEG")))
    };
    let (w, h) = (side(width)?, side(height)?);
    let mut encoder = JpegEncoder::new(out, JPEG_QUALITY);
    encoder.set_sampling_factor(SamplingFactor::R_4_2_0);
    encoder.set_optimized_huffman_tables(true);
    encoder.set_progressive(true);
    if let Some(icc) = icc {
        // Refused only for a profile over the 255 APP2 segments JPEG can carry (about 16 MiB),
        // which no real profile is; the variant is then shown as sRGB.
        let _ = encoder.add_icc_profile(icc);
    }
    encoder
        .encode(pixels, w, h, ColorType::Rgb)
        .map_err(|e| ImagingError::Encode(e.to_string()))
}

/// Carry the original's colour profile onto a WebP or PNG variant.
fn set_profile(encoder: &mut impl ImageEncoder, icc: Option<&Vec<u8>>) {
    if let Some(icc) = icc {
        // Both encoders embed any profile; one refuses only if it has no profile support.
        let _ = encoder.set_icc_profile(icc.clone());
    }
}
