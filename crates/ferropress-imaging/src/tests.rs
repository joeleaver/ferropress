use image::codecs::png::PngEncoder;
use image::{ExtendedColorType, GenericImageView, ImageEncoder, ImageFormat, Rgba};

use super::fixtures::{exif_with_orientation, jpeg, photo};
use super::*;

fn png_rgba(width: u32, height: u32, alpha: impl Fn(u32, u32) -> u8) -> Vec<u8> {
    let image = image::RgbaImage::from_fn(width, height, |x, y| {
        Rgba([(x % 256) as u8, (y % 256) as u8, 90, alpha(x, y)])
    });
    let mut out = Vec::new();
    PngEncoder::new(&mut out)
        .write_image(image.as_raw(), width, height, ExtendedColorType::Rgba8)
        .unwrap();
    out
}

/// The PNG chunk `kind` with `data`, CRC included.
fn png_chunk(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let mut crc_input = kind.to_vec();
    crc_input.extend_from_slice(data);
    let mut chunk = (data.len() as u32).to_be_bytes().to_vec();
    chunk.extend_from_slice(&crc_input);
    chunk.extend_from_slice(&crc32(&crc_input).to_be_bytes());
    chunk
}

/// CRC-32 (IEEE), as PNG chunks carry it.
fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in bytes {
        crc ^= u32::from(b);
        for _ in 0..8 {
            crc = if crc & 1 == 1 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

fn decoded_size(bytes: &[u8]) -> (u32, u32) {
    image::load_from_memory(bytes).unwrap().dimensions()
}

#[test]
fn variants_keep_the_aspect_ratio_and_are_jpeg_for_an_opaque_photo() {
    let original = jpeg(&photo(1200, 900), None, None);
    let variants = make_variants(&original, &[320, 640, 1024]).unwrap();
    let sizes: Vec<(u32, u32)> = variants.iter().map(|v| (v.width, v.height)).collect();
    assert_eq!(sizes, vec![(320, 240), (640, 480), (1024, 768)]);
    for v in &variants {
        assert_eq!(v.mime, "image/jpeg");
        assert_eq!(
            image::guess_format(&v.bytes).unwrap(),
            ImageFormat::Jpeg,
            "{}w",
            v.width
        );
        assert_eq!(decoded_size(&v.bytes), (v.width, v.height));
    }
}

#[test]
fn a_thumbnail_variant_of_a_large_photo_is_tens_of_kilobytes() {
    let original = jpeg(&photo(3000, 3750), None, None);
    assert!(
        original.len() > 500_000,
        "fixture is {} bytes",
        original.len()
    );
    let thumb = &make_variants(&original, &[320]).unwrap()[0];
    assert_eq!((thumb.width, thumb.height), (320, 400));
    assert!(
        thumb.bytes.len() < 60_000,
        "320 px variant is {} bytes",
        thumb.bytes.len()
    );
}

#[test]
fn exif_orientation_is_applied_and_reported_by_the_probe() {
    // Stored 1200 × 800, tagged "rotate 90° clockwise to display" (orientation 6).
    let original = jpeg(&photo(1200, 800), Some(exif_with_orientation(6)), None);
    let probe = probe(&original).unwrap();
    assert_eq!((probe.width, probe.height), (800, 1200));
    assert!(!probe.animated);
    let v = &make_variants(&original, &[320]).unwrap()[0];
    assert_eq!((v.width, v.height), (320, 480));
    assert_eq!(decoded_size(&v.bytes), (320, 480));
}

#[test]
fn metadata_is_stripped_but_the_colour_profile_is_kept() {
    let icc = profile(b"RGB ");
    let original = jpeg(
        &photo(900, 600),
        Some(exif_with_orientation(1)),
        Some(icc.clone()),
    );
    let contains = |hay: &[u8], needle: &[u8]| hay.windows(needle.len()).any(|w| w == needle);
    assert!(contains(&original, b"SecretCam"));
    let v = &make_variants(&original, &[320]).unwrap()[0];
    assert!(
        !contains(&v.bytes, b"SecretCam"),
        "EXIF leaked into the variant"
    );
    assert!(
        !contains(&v.bytes, b"Exif\0\0"),
        "an EXIF segment was written"
    );
    assert!(contains(&v.bytes, &icc), "the ICC profile was dropped");
}

/// The first bytes of an ICC profile naming `space` as its data colour space (header bytes
/// 16-19), with a marker to find it by.
fn profile(space: &[u8; 4]) -> Vec<u8> {
    let mut icc = vec![0u8; 16];
    icc.extend_from_slice(space);
    icc.extend_from_slice(b"fake-icc-profile-body-for-the-test");
    icc
}

/// A variant's pixels are RGB, so a profile for another colour model (here greyscale) would
/// misdescribe them: it is left out, and the variant is read as sRGB.
#[test]
fn a_profile_for_another_colour_model_is_left_out() {
    let grey = profile(b"GRAY");
    let original = jpeg(&photo(900, 600), None, Some(grey.clone()));
    let v = &make_variants(&original, &[320]).unwrap()[0];
    assert!(!v.bytes.windows(grey.len()).any(|w| w == grey.as_slice()));
}

/// WebP sides stop at 16383 px: a transparent strip whose variant is taller than that is
/// encoded as PNG, still lossless, rather than losing its variants.
#[test]
fn a_transparent_variant_too_tall_for_webp_is_png() {
    let strip = png_rgba(400, 20_000, |x, _| if x < 200 { 0 } else { 255 });
    let v = &make_variants(&strip, &[320]).unwrap()[0];
    assert_eq!((v.width, v.height), (320, 16_000));
    assert_eq!(v.mime, "image/webp", "16000 px still fits WebP");
    let taller = png_rgba(330, 20_000, |x, _| if x < 100 { 0 } else { 255 });
    let v = &make_variants(&taller, &[320]).unwrap()[0];
    assert_eq!((v.width, v.height), (320, 19_394));
    assert_eq!(v.mime, "image/png");
    assert_eq!(image::guess_format(&v.bytes).unwrap(), ImageFormat::Png);
}

#[test]
fn transparency_gives_lossless_webp_and_an_opaque_alpha_channel_gives_jpeg() {
    let see_through = png_rgba(800, 400, |x, _| if x < 400 { 0 } else { 255 });
    let v = &make_variants(&see_through, &[320]).unwrap()[0];
    assert_eq!(v.mime, "image/webp");
    assert_eq!(image::guess_format(&v.bytes).unwrap(), ImageFormat::WebP);
    let img = image::load_from_memory(&v.bytes).unwrap();
    assert_eq!(img.dimensions(), (320, 160));
    assert!(img.color().has_alpha());

    let opaque = png_rgba(800, 400, |_, _| 255);
    assert_eq!(
        make_variants(&opaque, &[320]).unwrap()[0].mime,
        "image/jpeg"
    );
}

/// A complete, empty zlib stream: an IDAT the header parser accepts.
const TINY_ZLIB: &[u8] = &[0x78, 0x9c, 0x03, 0x00, 0x00, 0x00, 0x00, 0x01];

#[test]
fn a_declared_canvas_over_the_bounds_is_refused_from_its_header() {
    // A PNG declaring 20000 × 20000 (400 MP) with a few bytes of pixel data: refused
    // before allocating.
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&20_000u32.to_be_bytes());
    ihdr.extend_from_slice(&20_000u32.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
    let mut bomb = b"\x89PNG\r\n\x1a\n".to_vec();
    bomb.extend(png_chunk(b"IHDR", &ihdr));
    bomb.extend(png_chunk(b"IDAT", TINY_ZLIB));
    bomb.extend(png_chunk(b"IEND", &[]));
    assert!(matches!(
        make_variants(&bomb, &[320]),
        Err(ImagingError::TooLarge)
    ));

    // Past the per-side bound, the decoder's own limits refuse it.
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&30_000u32.to_be_bytes());
    ihdr.extend_from_slice(&10u32.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
    let mut wide = b"\x89PNG\r\n\x1a\n".to_vec();
    wide.extend(png_chunk(b"IHDR", &ihdr));
    wide.extend(png_chunk(b"IDAT", TINY_ZLIB));
    wide.extend(png_chunk(b"IEND", &[]));
    assert!(matches!(
        make_variants(&wide, &[320]),
        Err(ImagingError::TooLarge)
    ));
}

/// The memory bound counts bytes, not pixels: a 6000 × 6000 canvas (36 MP, under the
/// pixel cap) at 16 bits per RGBA channel needs a 288 MB buffer, over
/// [`MAX_DECODE_ALLOC`], and is refused before that buffer is allocated.
#[test]
fn a_deep_canvas_over_the_memory_bound_is_refused_before_allocating() {
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&6_000u32.to_be_bytes());
    ihdr.extend_from_slice(&6_000u32.to_be_bytes());
    ihdr.extend_from_slice(&[16, 6, 0, 0, 0]);
    let mut deep = b"\x89PNG\r\n\x1a\n".to_vec();
    deep.extend(png_chunk(b"IHDR", &ihdr));
    deep.extend(png_chunk(b"IDAT", TINY_ZLIB));
    deep.extend(png_chunk(b"IEND", &[]));
    const { assert!(6_000u64 * 6_000 * 8 > MAX_DECODE_ALLOC) };
    assert!(matches!(
        make_variants(&deep, &[320]),
        Err(ImagingError::TooLarge)
    ));
}

#[test]
fn an_animated_png_gets_no_variants() {
    let still = png_rgba(640, 480, |_, _| 255);
    // Insert an `acTL` (animation control) chunk right after IHDR (8-byte signature +
    // 25-byte IHDR chunk): the mark of an APNG.
    let mut actl = Vec::new();
    actl.extend_from_slice(&2u32.to_be_bytes());
    actl.extend_from_slice(&0u32.to_be_bytes());
    let mut animated = still[..33].to_vec();
    animated.extend(png_chunk(b"acTL", &actl));
    animated.extend_from_slice(&still[33..]);
    assert!(probe(&animated).unwrap().animated);
    assert!(matches!(
        make_variants(&animated, &[320]),
        Err(ImagingError::Animated)
    ));
}

#[test]
fn bytes_that_are_not_a_readable_image_are_refused() {
    assert!(matches!(
        make_variants(b"not an image at all", &[320]),
        Err(ImagingError::Unsupported)
    ));
    let gif = b"GIF89a\x01\x00\x01\x00\x00\x00\x00;";
    assert!(matches!(
        make_variants(gif, &[320]),
        Err(ImagingError::Unsupported)
    ));
    let original = jpeg(&photo(800, 600), None, None);
    assert!(matches!(
        // Cut inside the header: a JPEG cut in its scan data still decodes (the decoder
        // fills the missing rows), but one with no complete header cannot.
        make_variants(&original[..120], &[320]),
        Err(ImagingError::Decode(_))
    ));
}

#[test]
fn a_width_that_is_not_a_downscale_is_refused() {
    let original = jpeg(&photo(640, 480), None, None);
    assert!(matches!(
        make_variants(&original, &[640]),
        Err(ImagingError::Encode(_))
    ));
}

#[test]
fn scaled_heights_round_to_the_nearest_pixel() {
    assert_eq!(encode::scaled_height(1200, 900, 320), 240);
    assert_eq!(encode::scaled_height(1000, 333, 320), 107); // 106.56
    assert_eq!(encode::scaled_height(10_000, 10, 320), 1); // never zero
}

/// The sampling factors of each component in a baseline or progressive JPEG's frame header
/// (`0x22` is 2×2: 4:2:0 chroma when the luma has it and the chroma `0x11`).
fn jpeg_sampling(bytes: &[u8]) -> Vec<u8> {
    let mut i = 2;
    while i + 4 <= bytes.len() {
        let (marker, len) = (
            bytes[i + 1],
            usize::from(u16::from_be_bytes([bytes[i + 2], bytes[i + 3]])),
        );
        if matches!(marker, 0xC0 | 0xC2) {
            let components = usize::from(bytes[i + 9]);
            return (0..components).map(|k| bytes[i + 11 + 3 * k]).collect();
        }
        i += 2 + len;
    }
    panic!("no frame header");
}

#[test]
fn an_opaque_variant_is_a_progressive_jpeg_with_subsampled_chroma() {
    let original = jpeg(&photo(1200, 900), None, None);
    let variant = &make_variants(&original, &[640]).unwrap()[0];
    assert_eq!(
        jpeg_sampling(&variant.bytes),
        vec![0x22, 0x11, 0x11],
        "4:2:0"
    );
    assert!(
        variant.bytes.windows(2).any(|w| w == [0xFF, 0xC2]),
        "progressive (SOF2)"
    );
}
