//! Test pictures for the image pipeline's tests and for the crates that serve its
//! output: a photo-like image, its JPEG encoding with optional EXIF and ICC, and an EXIF
//! block naming an orientation. Built only for tests (`cfg(test)`) or with the `fixtures`
//! feature, which other crates enable as a dev-dependency.

use image::codecs::jpeg::JpegEncoder;
use image::{ExtendedColorType, ImageEncoder, Rgb, RgbImage};

/// A photo-like test picture: smooth gradients with a little texture, so JPEG sizes are
/// in the range real photographs give (pure noise would not compress at all, a flat fill
/// would compress to nothing).
pub fn photo(width: u32, height: u32) -> RgbImage {
    RgbImage::from_fn(width, height, |x, y| {
        let grain = ((x.wrapping_mul(7919) ^ y.wrapping_mul(104_729)) % 23) as u8;
        Rgb([
            ((x * 255 / width) as u8).saturating_add(grain),
            ((y * 255 / height) as u8).saturating_add(grain / 2),
            (((x + y) * 127 / (width + height)) as u8).saturating_add(grain),
        ])
    })
}

/// `image` encoded as JPEG at quality 92, with optional EXIF (a TIFF structure) and ICC.
pub fn jpeg(image: &RgbImage, exif: Option<Vec<u8>>, icc: Option<Vec<u8>>) -> Vec<u8> {
    let mut out = Vec::new();
    let mut encoder = JpegEncoder::new_with_quality(&mut out, 92);
    if let Some(exif) = exif {
        encoder.set_exif_metadata(exif).unwrap();
    }
    if let Some(icc) = icc {
        encoder.set_icc_profile(icc).unwrap();
    }
    let (w, h) = image.dimensions();
    encoder
        .write_image(image.as_raw(), w, h, ExtendedColorType::Rgb8)
        .unwrap();
    out
}

/// A little-endian TIFF structure holding one IFD0 entry, `Orientation = value`, plus a
/// camera make, the kind of personal metadata a variant must not carry.
pub fn exif_with_orientation(value: u16) -> Vec<u8> {
    let make = b"SecretCam\0";
    let mut t = Vec::new();
    t.extend_from_slice(b"II*\0");
    t.extend_from_slice(&8u32.to_le_bytes()); // IFD0 at offset 8
    t.extend_from_slice(&2u16.to_le_bytes()); // two entries
    // Make (0x010F), ASCII, stored after the IFD.
    let make_offset = 8 + 2 + 2 * 12 + 4;
    t.extend_from_slice(&0x010Fu16.to_le_bytes());
    t.extend_from_slice(&2u16.to_le_bytes());
    t.extend_from_slice(&(make.len() as u32).to_le_bytes());
    t.extend_from_slice(&(make_offset as u32).to_le_bytes());
    // Orientation (0x0112), SHORT, inline.
    t.extend_from_slice(&0x0112u16.to_le_bytes());
    t.extend_from_slice(&3u16.to_le_bytes());
    t.extend_from_slice(&1u32.to_le_bytes());
    t.extend_from_slice(&value.to_le_bytes());
    t.extend_from_slice(&[0, 0]);
    t.extend_from_slice(&0u32.to_le_bytes()); // no next IFD
    t.extend_from_slice(make);
    t
}

/// A `width`×`height` photo as a quality-92 JPEG, the way a camera or phone delivers one.
pub fn photo_jpeg(width: u32, height: u32) -> Vec<u8> {
    jpeg(&photo(width, height), None, None)
}
