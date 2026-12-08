//! Whether a written image or font is what its extension says (`docs/design/theme-editing.md`,
//! section 4.5, "Asset types").
//!
//! A stored asset is served with the media type its extension names (and `nosniff`), so a
//! file whose bytes are some other format never renders as anything else; but it would not
//! work either, and nothing would say why. A draft write therefore checks each binary asset's
//! leading bytes (its file signature) against its extension and refuses a mismatch, naming
//! the format it expected. Text assets are checked as UTF-8 instead (`limits`).

use crate::themes::gate::Issue;

/// Whether some bytes are of a format.
type Matcher = fn(&[u8]) -> bool;

/// What a binary asset of extension `ext` must start with, and the format's name.
fn expected(ext: &str) -> Option<(&'static str, Matcher)> {
    Some(match ext {
        "png" => ("a PNG image", |b| b.starts_with(b"\x89PNG\r\n\x1a\n")),
        "jpg" | "jpeg" => ("a JPEG image", |b| b.starts_with(&[0xff, 0xd8, 0xff])),
        "gif" => ("a GIF image", |b| {
            b.starts_with(b"GIF87a") || b.starts_with(b"GIF89a")
        }),
        "webp" => ("a WebP image", |b| {
            b.len() >= 12 && &b[..4] == b"RIFF" && &b[8..12] == b"WEBP"
        }),
        "avif" => ("an AVIF image", is_avif),
        "ico" => ("an ICO icon", |b| b.starts_with(&[0, 0, 1, 0])),
        "woff" => ("a WOFF font", |b| b.starts_with(b"wOFF")),
        "woff2" => ("a WOFF2 font", |b| b.starts_with(b"wOF2")),
        // TrueType and OpenType are one container (sfnt): its version tag is TrueType
        // outlines (0x00010000, or Apple's `true`) or CFF outlines (`OTTO`), under either
        // extension.
        "ttf" | "otf" => ("a TrueType or OpenType font", is_sfnt),
        _ => return None,
    })
}

fn is_sfnt(b: &[u8]) -> bool {
    b.starts_with(&[0, 1, 0, 0]) || b.starts_with(b"OTTO") || b.starts_with(b"true")
}

/// An ISO-BMFF `ftyp` box first, naming the `avif` or `avis` brand as its major brand or
/// among its compatible ones.
///
/// A box starts with its 32-bit size and its type. Size 1 means a 64-bit size follows the
/// type, and size 0 that the box runs to the end of the file (ISO/IEC 14496-12, 4.2); both
/// are valid for `ftyp`, if rare.
fn is_avif(b: &[u8]) -> bool {
    if b.len() < 8 || &b[4..8] != b"ftyp" {
        return false;
    }
    let (header, size) = match u32::from_be_bytes([b[0], b[1], b[2], b[3]]) {
        0 => (8, b.len()),
        1 => {
            let Some(large) = b.get(8..16) else {
                return false;
            };
            let large = u64::from_be_bytes(large.try_into().expect("eight bytes"));
            (16, usize::try_from(large).unwrap_or(usize::MAX))
        }
        n => (8, n as usize),
    };
    // The major brand and the minor version follow the header, then the compatible brands
    // run to the end of the box.
    let brands = header + 8;
    if size < brands || b.len() < brands {
        return false;
    }
    let end = size.min(b.len());
    std::iter::once(&b[header..header + 4])
        .chain(
            b[brands..end]
                .as_chunks::<4>()
                .0
                .iter()
                .map(<[u8; 4]>::as_slice),
        )
        .any(|brand| brand == b"avif" || brand == b"avis")
}

/// Why bytes that are not of their extension's format can't be used, when they are a near
/// miss that "its first bytes do not match" would not explain: a TrueType or OpenType
/// **collection** (`ttcf`, several fonts in one file, usually a `.ttc`) saved as `.ttf` or
/// `.otf`. A browser loads a web font from one font, not from a collection, so it is refused,
/// saying how to get a single font out of it.
fn near_miss(ext: &str, b: &[u8]) -> Option<&'static str> {
    match ext {
        "ttf" | "otf" if b.starts_with(b"ttcf") => Some(
            "is a font collection (several fonts in one file, a .ttc), which browsers do not \
             load as a web font: save the one font you need from it as its own .ttf, .otf or \
             .woff2 file",
        ),
        _ => None,
    }
}

/// Why binary asset `path` (extension `ext`, lowercase) holds bytes of another format, if it
/// does. `None` for a type with no signature to check, and for bytes that match.
pub(super) fn signature_issue(path: &str, ext: &str, bytes: &[u8]) -> Option<Issue> {
    let (format, matches) = expected(ext)?;
    if matches(bytes) {
        return None;
    }
    let message = match near_miss(ext, bytes) {
        Some(why) => format!("{path} {why}"),
        None => format!(
            "{path} is not {format}: its first bytes do not match the .{ext} format, so \
             browsers could not use it"
        ),
    };
    Some(Issue::error("asset-content", message).in_file(path, None))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::themes::gate::BINARY_ASSET_TYPES;

    fn ok(ext: &str, bytes: &[u8]) -> bool {
        signature_issue("assets/x", ext, bytes).is_none()
    }

    #[test]
    fn every_binary_type_has_a_signature() {
        for ext in BINARY_ASSET_TYPES {
            assert!(expected(ext).is_some(), "{ext}");
            assert!(!ok(ext, b""), "an empty .{ext} is not one");
            assert!(!ok(ext, b"<html><script>"), "markup is not a .{ext}");
        }
    }

    #[test]
    fn each_format_is_recognised_by_its_leading_bytes() {
        assert!(ok("png", b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR"));
        assert!(ok("jpg", &[0xff, 0xd8, 0xff, 0xe0]) && ok("jpeg", &[0xff, 0xd8, 0xff, 0xdb]));
        assert!(ok("gif", b"GIF89a..") && ok("gif", b"GIF87a..") && !ok("gif", b"GIF90a"));
        assert!(ok("webp", b"RIFF\x10\0\0\0WEBPVP8 "));
        assert!(!ok("webp", b"RIFF\x10\0\0\0WAVEfmt "), "a WAV is RIFF too");
        assert!(ok("ico", &[0, 0, 1, 0, 1, 0]) && !ok("ico", &[0, 0, 2, 0]));
        assert!(ok("woff", b"wOFF\0\x01") && ok("woff2", b"wOF2\0\x01"));
        assert!(!ok("woff2", b"wOFF\0\x01"), "WOFF 1 is not WOFF2");
        for ext in ["ttf", "otf"] {
            assert!(ok(ext, &[0, 1, 0, 0, 0, 0x10]) && ok(ext, b"OTTO\0\x0b"));
        }
    }

    #[test]
    fn an_avif_names_its_brand_in_the_ftyp_box() {
        let major = b"\0\0\0\x18ftypavif\0\0\0\0mif1miaf";
        let compatible = b"\0\0\0\x18ftypmif1\0\0\0\0avifmiaf";
        let heic = b"\0\0\0\x18ftypheic\0\0\0\0mif1heic";
        assert!(ok("avif", major) && ok("avif", compatible) && !ok("avif", heic));
        // A brand past the box's own size is not one of its brands.
        let short = b"\0\0\0\x10ftypmif1\0\0\0\0avif";
        assert!(!ok("avif", short));
    }

    /// Size 0 (the box runs to the end of the file) and size 1 (a 64-bit size follows the
    /// type) are valid `ftyp` sizes. Fails if either is refused, or read as a 32-bit size.
    #[test]
    fn an_avif_ftyp_box_may_run_to_the_end_or_give_a_64_bit_size() {
        assert!(ok("avif", b"\0\0\0\0ftypmif1\0\0\0\0miafavif"));
        assert!(!ok("avif", b"\0\0\0\0ftypmif1\0\0\0\0miafheic"));
        let large = |size: u8, brands: &[u8]| {
            let mut b = b"\0\0\0\x01ftyp\0\0\0\0\0\0\0".to_vec();
            b.push(size);
            b.extend_from_slice(b"mif1\0\0\0\0");
            b.extend_from_slice(brands);
            b
        };
        assert!(ok("avif", &large(32, b"miafavif")));
        assert!(!ok("avif", &large(32, b"miafheic")), "no avif brand");
        assert!(
            !ok("avif", &large(28, b"miafavif")),
            "avif lies past the box"
        );
        assert!(
            !ok("avif", b"\0\0\0\x01ftypmif1"),
            "a 64-bit size cut short"
        );
    }

    /// Fails while a collection gets only the generic "first bytes do not match" message.
    #[test]
    fn a_font_collection_is_refused_saying_what_it_is() {
        for ext in ["ttf", "otf"] {
            let issue = signature_issue("assets/fonts/a.ttf", ext, b"ttcf\0\x02\0\0").unwrap();
            assert!(
                issue.message.contains("font collection"),
                "{}",
                issue.message
            );
            assert!(issue.message.contains(".woff2"), "{}", issue.message);
        }
    }

    #[test]
    fn a_mismatch_names_the_file_and_the_format() {
        let issue = signature_issue("assets/img/logo.png", "png", b"GIF89a").unwrap();
        assert_eq!(issue.check, "asset-content");
        assert_eq!(issue.path.as_deref(), Some("assets/img/logo.png"));
        assert!(issue.message.contains("a PNG image"), "{}", issue.message);
    }
}
