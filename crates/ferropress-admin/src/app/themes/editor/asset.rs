//! Images and fonts in a theme, as the editor shows and uploads them: what type
//! a path is, what an upload may be and where it goes, what the preview says
//! about the file, and how a template links it. Plain data, tested here; the
//! browser side (the picker, reading the bytes, the font face, the markup) is in
//! [`super::upload`].
//!
//! The types and the size limit mirror the server's
//! (`ferropress_serve::themes::gate::BINARY_ASSET_TYPES` and
//! `themes::assets::MAX_ASSET_BYTES`), which stays the authority: a file let
//! through here can still be refused, and the dialog then shows the server's
//! reasons. Checking first spares sending 16 MiB only to be told no.

use std::rc::Rc;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;

use super::super::diff_view::size_text;
use super::model;
use crate::api::themes::FileEntry;

/// The most an image or a font may be.
pub(super) const MAX_ASSET_BYTES: u64 = 16 * 1024 * 1024;

const IMAGE_TYPES: [&str; 7] = ["png", "jpg", "jpeg", "gif", "webp", "avif", "ico"];
const FONT_TYPES: [&str; 4] = ["woff", "woff2", "ttf", "otf"];

/// What the file picker offers.
pub(super) const ACCEPT: &str = ".png,.jpg,.jpeg,.gif,.webp,.avif,.ico,.woff,.woff2,.ttf,.otf";

/// The folder a theme serves its static files from.
const ASSETS: &str = "assets";

/// What a file is, by its extension.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    Image,
    Font,
    /// Not text, but no image or font type either (a deployed folder can hold
    /// one): shown by its size only.
    Other,
}

/// The lower-case extension of the file `path` names, if it has one: what
/// follows its name's last dot, as the server's gate reads it (so `.png` is a
/// PNG there and here).
fn extension(path: &str) -> Option<String> {
    let name = path.rsplit('/').next()?;
    let (_, ext) = name.rsplit_once('.')?;
    Some(ext.to_ascii_lowercase())
}

/// What `path` is, by its extension.
pub(super) fn kind_of(path: &str) -> Kind {
    match extension(path) {
        Some(ext) if IMAGE_TYPES.contains(&ext.as_str()) => Kind::Image,
        Some(ext) if FONT_TYPES.contains(&ext.as_str()) => Kind::Font,
        _ => Kind::Other,
    }
}

/// The media type the site serves `path` with.
pub(super) fn mime_of(path: &str) -> &'static str {
    match extension(path).as_deref() {
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("webp") => "image/webp",
        Some("avif") => "image/avif",
        Some("ico") => "image/x-icon",
        Some("woff") => "font/woff",
        Some("woff2") => "font/woff2",
        Some("ttf") => "font/ttf",
        Some("otf") => "font/otf",
        _ => "application/octet-stream",
    }
}

/// "JPEG image", "WOFF2 font", "binary file".
fn type_label(path: &str) -> String {
    let ext = extension(path).unwrap_or_default();
    let name = if ext == "jpg" {
        "JPEG".to_owned()
    } else {
        ext.to_ascii_uppercase()
    };
    match kind_of(path) {
        Kind::Image => format!("{name} image"),
        Kind::Font => format!("{name} font"),
        Kind::Other => "Binary file".to_owned(),
    }
}

/// Whether `a` and `b` are the same type, so one may replace the other
/// (`.jpg` and `.jpeg` are).
fn same_type(a: &str, b: &str) -> bool {
    mime_of(a) == mime_of(b) && kind_of(a) != Kind::Other
}

/// How a template links the asset at `path`: `{{ asset_url('img/hero.jpg') }}`.
/// None for a file outside `assets/`, which the site doesn't serve.
pub(super) fn asset_link(path: &str) -> Option<String> {
    let rel = path.strip_prefix(ASSETS)?.strip_prefix('/')?;
    let quoted = rel.replace('\\', "\\\\").replace('\'', "\\'");
    Some(format!("{{{{ asset_url('{quoted}') }}}}"))
}

/// An image or a font open in the editor.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Asset {
    pub(super) path: String,
    pub(super) size: u64,
    pub(super) kind: Kind,
    /// The bytes, base64 (as the server sent them, or as a Replace sends them), shared so
    /// reading the signal does not copy them.
    pub(super) encoded: Rc<String>,
    /// An image's width and height, read from its header.
    pub(super) dimensions: Option<(usize, usize)>,
    /// The family a font was loaded under for its specimen.
    pub(super) family: Option<String>,
}

impl Asset {
    /// The asset at `path`, whose bytes are `bytes` (`encoded` in base64).
    pub(super) fn new(path: String, bytes: &[u8], encoded: Rc<String>) -> Asset {
        let kind = kind_of(&path);
        let dimensions = match kind {
            Kind::Image => imagesize::blob_size(bytes)
                .ok()
                .map(|s| (s.width, s.height)),
            Kind::Font | Kind::Other => None,
        };
        Asset {
            path,
            size: bytes.len() as u64,
            kind,
            encoded,
            dimensions,
            family: None,
        }
    }

    /// The bytes as a `data:` URL, for an `<img>`.
    pub(super) fn data_url(&self) -> String {
        format!("data:{};base64,{}", mime_of(&self.path), self.encoded)
    }

    /// "JPEG image · 1600 × 900 · 179.7 KB".
    pub(super) fn facts(&self) -> String {
        let mut facts = vec![type_label(&self.path)];
        if let Some((w, h)) = self.dimensions {
            facts.push(format!("{w} \u{00D7} {h}"));
        }
        facts.push(size_text(self.size));
        facts.join(" \u{00B7} ")
    }
}

/// Decode what the server sent for a non-text file.
pub(super) fn decode(encoded: &str) -> Result<Vec<u8>, String> {
    STANDARD
        .decode(encoded)
        .map_err(|e| format!("The server sent bytes that aren\u{2019}t base64 ({e})."))
}

/// `bytes` as the draft write sends them.
pub(super) fn encode(bytes: &[u8]) -> Rc<String> {
    Rc::new(STANDARD.encode(bytes))
}

/// Whether a picked file named `name`, `size` bytes, may be uploaded.
pub(super) fn check_pick(name: &str, size: u64) -> Result<(), String> {
    if kind_of(name) == Kind::Other {
        return Err(format!(
            "{name} can\u{2019}t go in a theme. A theme can hold png, jpg, gif, webp, avif and ico \
             images and woff, woff2, ttf and otf fonts. Text files (CSS, JS, SVG) are made with + File."
        ));
    }
    if size > MAX_ASSET_BYTES {
        return Err(format!(
            "{name} is {}; an image or a font may be at most 16 MB.",
            size_text(size)
        ));
    }
    Ok(())
}

/// Whether a picked file named `name` may replace the asset at `path`: it must
/// be the same type, since the path (and every link to it) stays.
pub(super) fn check_replacement(path: &str, name: &str) -> Result<(), String> {
    if same_type(path, name) {
        return Ok(());
    }
    let shown = path.rsplit('/').next().unwrap_or(path);
    Err(format!(
        "{name} isn\u{2019}t the same type as {shown} ({}). Pick a file of the same type, or upload {name} under its own name.",
        type_label(path)
    ))
}

/// The asset a Replace just wrote, for its banner (shown until another file opens).
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Replaced {
    pub(super) path: String,
    /// How the draft's file now stands against the one the site serves at that path;
    /// `None` until the listings say, or if they could not be read.
    pub(super) against_live: Option<LiveCopy>,
}

/// How a draft's file stands against the site's live file at the same path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum LiveCopy {
    /// The site serves the very same file (by hash).
    Same,
    /// The site serves another file at this path (or one whose hash isn't known).
    Different,
    /// The site serves no file at this path: it exists only in the draft.
    Absent,
}

/// How `path` in the `draft` listing stands against the `live` one, by hash: a Replace
/// may put back what the site already serves, or replace a file that only the draft has.
pub(super) fn live_copy(live: &[FileEntry], draft: &[FileEntry], path: &str) -> LiveCopy {
    let entry = |files: &[FileEntry]| {
        files
            .iter()
            .find(|f| f.path == path && f.status != "deleted")
            .map(|f| f.sha256.clone())
    };
    match (entry(live), entry(draft)) {
        (None, _) => LiveCopy::Absent,
        (Some(l), Some(d)) if !l.is_empty() && l == d => LiveCopy::Same,
        _ => LiveCopy::Different,
    }
}

/// The Replace banner's heading, and what it adds once it is known how the draft's
/// file stands against the one the site serves.
pub(super) fn replaced_note(
    against_live: Option<LiveCopy>,
) -> (&'static str, Option<&'static str>) {
    match against_live {
        Some(LiveCopy::Different) => (
            "Replaced in the draft.",
            Some("The site keeps serving the old file until the draft is published."),
        ),
        Some(LiveCopy::Same) => (
            "Replaced in the draft, with the file the site already serves.",
            Some("Publishing leaves this file as it is."),
        ),
        Some(LiveCopy::Absent) => (
            "Replaced in the draft.",
            Some("This file is only in the draft; the site serves it once the draft is published."),
        ),
        None => ("Replaced in the draft.", None),
    }
}

/// Where an upload of a file named `name` into `folder` goes. Images and fonts
/// are served only from `assets/`.
pub(super) fn upload_path(folder: &str, name: &str) -> Result<String, &'static str> {
    let folder = folder.trim().trim_start_matches("./").trim_end_matches('/');
    if folder != ASSETS && !folder.starts_with("assets/") {
        return Err("Images and fonts go in the assets folder, such as assets/img/.");
    }
    let path = format!("{folder}/{name}");
    model::check_path_shape(&path)?;
    Ok(path)
}

/// The folder the upload dialog starts in: the folder of the file picked in
/// the tree if that is inside `assets/`, else `assets/img/`.
pub(super) fn default_folder(selected: Option<&str>) -> String {
    selected
        .and_then(|p| p.rsplit_once('/'))
        .map(|(dir, _)| dir)
        .filter(|dir| *dir == ASSETS || dir.starts_with("assets/"))
        .map_or_else(|| "assets/img/".to_owned(), |dir| format!("{dir}/"))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 3 × 2 PNG: its signature and IHDR are all `imagesize` reads.
    fn png_3x2() -> Vec<u8> {
        let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
        png.extend_from_slice(&3u32.to_be_bytes());
        png.extend_from_slice(&2u32.to_be_bytes());
        png.extend_from_slice(&[8, 6, 0, 0, 0, 0, 0, 0, 0]);
        png
    }

    #[test]
    fn a_path_is_an_image_a_font_or_neither() {
        assert_eq!(kind_of("assets/img/Hero.JPG"), Kind::Image);
        assert_eq!(kind_of("assets/fonts/a.woff2"), Kind::Font);
        assert_eq!(kind_of("assets/img/a.svg"), Kind::Other);
        assert_eq!(kind_of("assets/img/.png"), Kind::Image);
        assert_eq!(kind_of("assets/img/png"), Kind::Other);
        assert_eq!(mime_of("a/b.jpeg"), "image/jpeg");
        assert_eq!(mime_of("a/b.ttf"), "font/ttf");
    }

    #[test]
    fn an_image_says_its_type_dimensions_and_size() {
        let bytes = png_3x2();
        let asset = Asset::new("assets/img/dot.png".into(), &bytes, encode(&bytes));
        assert_eq!(asset.kind, Kind::Image);
        assert_eq!(asset.dimensions, Some((3, 2)));
        assert_eq!(
            asset.facts(),
            "PNG image \u{00B7} 3 \u{00D7} 2 \u{00B7} 33 B"
        );
        assert!(
            asset
                .data_url()
                .starts_with("data:image/png;base64,iVBORw0KGgo")
        );
        assert_eq!(decode(&asset.encoded).unwrap(), bytes);

        let font = Asset::new(
            "assets/fonts/a.woff2".into(),
            b"wOF2rest",
            encode(b"wOF2rest"),
        );
        assert_eq!(font.dimensions, None);
        assert_eq!(font.facts(), "WOFF2 font \u{00B7} 8 B");
        let jpg = Asset::new("assets/img/a.jpg".into(), b"\xff\xd8", encode(b"\xff\xd8"));
        assert_eq!(jpg.facts(), "JPEG image \u{00B7} 2 B");
        assert!(decode("not base64!").is_err());
    }

    /// Fails while the banner says the site serves the old file whatever was put back, or
    /// when the site has no file at that path at all.
    #[test]
    fn the_replace_banner_says_how_the_draft_file_stands_against_live() {
        let entry = |path: &str, sha: &str, status: &str| FileEntry {
            path: path.to_owned(),
            size: 1,
            sha256: sha.to_owned(),
            kind: "asset".to_owned(),
            status: status.to_owned(),
        };
        let live = [entry("assets/a.png", "aa", "unchanged")];
        let same = [entry("assets/a.png", "aa", "unchanged")];
        let other = [entry("assets/a.png", "bb", "modified")];
        assert_eq!(live_copy(&live, &same, "assets/a.png"), LiveCopy::Same);
        assert_eq!(
            live_copy(&live, &other, "assets/a.png"),
            LiveCopy::Different
        );
        assert_eq!(
            live_copy(&[], &same, "assets/a.png"),
            LiveCopy::Absent,
            "new in the draft"
        );
        assert_eq!(
            live_copy(&live, &same, "assets/b.png"),
            LiveCopy::Absent,
            "another path"
        );
        let gone = [entry("assets/a.png", "aa", "deleted")];
        assert_eq!(
            live_copy(&gone, &same, "assets/a.png"),
            LiveCopy::Absent,
            "deleted live"
        );
        let unhashed = [entry("assets/a.png", "", "unchanged")];
        assert_eq!(
            live_copy(&unhashed, &unhashed, "assets/a.png"),
            LiveCopy::Different
        );

        let different = replaced_note(Some(LiveCopy::Different)).1.unwrap();
        assert!(different.contains("old file"));
        let (title, detail) = replaced_note(Some(LiveCopy::Same));
        assert!(title.contains("already serves"), "{title}");
        assert!(!detail.unwrap().contains("old file"));
        // A file only the draft has: there is no old file on the site to speak of.
        let absent = replaced_note(Some(LiveCopy::Absent)).1.unwrap();
        assert!(
            !absent.contains("old file") && absent.contains("only in the draft"),
            "{absent}"
        );
        assert_eq!(replaced_note(None).1, None);
    }

    #[test]
    fn a_template_links_an_asset_by_its_path_under_assets() {
        assert_eq!(
            asset_link("assets/img/hero.jpg").as_deref(),
            Some("{{ asset_url('img/hero.jpg') }}")
        );
        assert_eq!(
            asset_link("assets/img/it's.png").as_deref(),
            Some("{{ asset_url('img/it\\'s.png') }}")
        );
        assert_eq!(asset_link("img/hero.jpg"), None);
        assert_eq!(asset_link("assetsx/hero.jpg"), None);
    }

    #[test]
    fn an_upload_must_be_an_image_or_a_font_and_at_most_16_mib() {
        assert_eq!(check_pick("a.png", MAX_ASSET_BYTES), Ok(()));
        assert_eq!(check_pick("a.otf", 10), Ok(()));
        let big = check_pick("a.png", MAX_ASSET_BYTES + 1).unwrap_err();
        assert!(big.starts_with("a.png is 16.0 MB;"), "{big}");
        for bad in ["banner.bmp", "font.eot", "site.css", "noext"] {
            assert!(
                check_pick(bad, 10)
                    .unwrap_err()
                    .contains("can\u{2019}t go in a theme")
            );
        }
    }

    #[test]
    fn a_replacement_is_the_same_type() {
        assert_eq!(check_replacement("assets/img/hero.jpg", "new.JPEG"), Ok(()));
        assert_eq!(check_replacement("assets/f/a.woff2", "b.woff2"), Ok(()));
        let err = check_replacement("assets/img/hero.jpg", "new.png").unwrap_err();
        assert_eq!(
            err,
            "new.png isn\u{2019}t the same type as hero.jpg (JPEG image). Pick a file of the same type, or upload new.png under its own name."
        );
        assert!(check_replacement("assets/f/a.woff", "a.woff2").is_err());
    }

    #[test]
    fn an_upload_goes_under_assets() {
        assert_eq!(
            upload_path("assets/img/", "a.png"),
            Ok("assets/img/a.png".into())
        );
        assert_eq!(
            upload_path(" ./assets ", "a.png"),
            Ok("assets/a.png".into())
        );
        assert_eq!(
            upload_path("assets/fonts", "a.ttf"),
            Ok("assets/fonts/a.ttf".into())
        );
        assert!(upload_path("img/", "a.png").is_err());
        assert!(upload_path("assetsx/", "a.png").is_err());
        assert!(upload_path("assets/../x/", "a.png").is_err());
        assert!(upload_path("assets//img", "a.png").is_err());
    }

    #[test]
    fn the_dialog_starts_in_the_picked_file_s_assets_folder() {
        assert_eq!(
            default_folder(Some("assets/fonts/a.woff2")),
            "assets/fonts/"
        );
        assert_eq!(default_folder(Some("assets/a.png")), "assets/");
        assert_eq!(default_folder(Some("partials/x.html")), "assets/img/");
        assert_eq!(default_folder(Some("base.html")), "assets/img/");
        assert_eq!(default_folder(None), "assets/img/");
    }
}
