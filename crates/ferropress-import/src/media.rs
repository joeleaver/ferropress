//! An attachment's files: the one WordPress serves as the original, and every
//! resized, scaled, rotated or edited copy it generated beside it — each an old
//! URL that should keep working once the file is a Ferropress media item.
//!
//! WordPress names its copies after the original, in the original's folder:
//!
//! - `name-WxH.ext`: a registered image size (`thumbnail`, `medium`, …);
//! - `name-scaled.ext`: a big upload scaled down to 2560px (since 5.3). It is the
//!   file `_wp_attached_file` names; the upload itself is `original_image`;
//! - `name-rotated.ext`: an upload turned upright from its EXIF orientation;
//! - `name-e1700000000000.ext`: a copy edited in the media editor (cropped,
//!   flipped), with its own sizes (`name-e1700000000000-150x150.ext`); the files
//!   from before the edit are listed in `_wp_attachment_backup_sizes`.
//!
//! The attachment's metadata lists the copies it made (`_wp_attachment_metadata`,
//! PHP-serialized). A copy the metadata no longer lists (a size from a theme long
//! gone) is still recognised by its name: [`strip_variant_suffix`].

use crate::phpser::{PhpValue, unserialize};
use crate::wxr::Item;

/// The files of one attachment, as paths under the uploads folder.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AttachmentFiles {
    /// The attachment's WordPress id.
    pub id: u64,
    /// The URL WordPress serves the attachment from (`<wp:attachment_url>`): the
    /// file to fetch.
    pub url: String,
    /// The path of that file under the uploads folder (`_wp_attached_file`), e.g.
    /// `2024/03/cat-scaled.jpg`. Empty when the export does not say.
    pub attached_file: String,
    /// Every other file of the attachment, under the uploads folder.
    pub variants: Vec<String>,
}

/// Why an attachment's metadata could not be read; its variants are then found
/// only by name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MetadataError {
    pub key: &'static str,
    pub why: String,
}

impl AttachmentFiles {
    /// Read an attachment item's files from its meta. A metadata value that does
    /// not parse is returned beside the files (which then hold only the attached
    /// file), for the report.
    pub fn from_item(item: &Item) -> (Self, Vec<MetadataError>) {
        let mut errors = Vec::new();
        let attached_file = item
            .meta("_wp_attached_file")
            .map(|f| f.trim().trim_start_matches('/').to_owned())
            .filter(|f| !f.is_empty())
            .unwrap_or_else(|| file_from_url(&item.attachment_url));
        let dir = match attached_file.rfind('/') {
            Some(i) => &attached_file[..=i],
            None => "",
        };
        let mut files = Self {
            id: item.id,
            url: item.attachment_url.trim().to_owned(),
            attached_file: attached_file.clone(),
            variants: Vec::new(),
        };

        let mut names: Vec<String> = Vec::new();
        if let Some(raw) = item
            .meta("_wp_attachment_metadata")
            .filter(|r| !r.trim().is_empty())
        {
            match unserialize(raw) {
                Ok(meta) => {
                    // `file` is the attached file again (with its folder).
                    if let Some(f) = meta.get("file").and_then(PhpValue::as_str) {
                        files.push_variant(f.trim_start_matches('/'));
                    }
                    if let Some(f) = meta.get("original_image").and_then(PhpValue::as_str) {
                        names.push(f.to_owned());
                    }
                    for (_, size) in meta.get("sizes").map(PhpValue::entries).unwrap_or_default() {
                        if let Some(f) = size.get("file").and_then(PhpValue::as_str) {
                            names.push(f.to_owned());
                        }
                    }
                }
                Err(e) => errors.push(MetadataError {
                    key: "_wp_attachment_metadata",
                    why: e.to_string(),
                }),
            }
        }
        if let Some(raw) = item
            .meta("_wp_attachment_backup_sizes")
            .filter(|r| !r.trim().is_empty())
        {
            match unserialize(raw) {
                Ok(backups) => {
                    for (_, size) in backups.entries() {
                        if let Some(f) = size.get("file").and_then(PhpValue::as_str) {
                            names.push(f.to_owned());
                        }
                    }
                }
                Err(e) => errors.push(MetadataError {
                    key: "_wp_attachment_backup_sizes",
                    why: e.to_string(),
                }),
            }
        }
        for name in names {
            // Sizes are bare file names in the attached file's folder.
            let name = name.trim();
            if !name.is_empty() && !name.contains('/') {
                files.push_variant(&format!("{dir}{name}"));
            }
        }
        (files, errors)
    }

    fn push_variant(&mut self, file: &str) {
        if !file.is_empty()
            && file != self.attached_file
            && !self.variants.iter().any(|v| v == file)
        {
            self.variants.push(file.to_owned());
        }
    }

    /// The attached file then every variant.
    pub fn files(&self) -> impl Iterator<Item = &str> {
        std::iter::once(self.attached_file.as_str())
            .filter(|f| !f.is_empty())
            .chain(self.variants.iter().map(String::as_str))
    }

    /// The uploads folder's URL (`https://example.org/wp-content/uploads/`): the
    /// attachment URL with the attached file's path taken off its end.
    pub fn uploads_base_url(&self) -> Option<String> {
        if self.attached_file.is_empty() {
            return None;
        }
        let url = self.url.split(['?', '#']).next().unwrap_or_default();
        let decoded = crate::urls::normalize_path(url);
        // Compare decoded forms, so `caf%C3%A9.jpg` matches `café.jpg`; cut the raw
        // URL at the same number of path segments.
        if !decoded.ends_with(&format!("/{}", self.attached_file)) {
            return None;
        }
        let segments = self.attached_file.split('/').count();
        let mut base = url;
        for _ in 0..segments {
            base = &base[..base.rfind('/')?];
        }
        Some(format!("{base}/"))
    }
}

/// The uploads-relative path of an attachment whose meta does not name its file (a
/// WordPress.com export has no `_wp_attached_file`): the path after
/// `/wp-content/uploads/`, else the year and month folders WordPress files uploads
/// under and the name (`2012/06/cat.jpg`, as `files.wordpress.com` serves them).
fn file_from_url(url: &str) -> String {
    let path = crate::urls::normalize_path(url.split(['?', '#']).next().unwrap_or_default());
    if let Some(i) = path.find("/wp-content/uploads/") {
        return path[i + "/wp-content/uploads/".len()..].to_owned();
    }
    let segments: Vec<&str> = path.rsplitn(4, '/').collect();
    match segments.as_slice() {
        [name, month, year, _] if is_year(year) && is_month(month) && !name.is_empty() => {
            format!("{year}/{month}/{name}")
        }
        _ => String::new(),
    }
}

fn is_year(s: &str) -> bool {
    s.len() == 4 && s.bytes().all(|b| b.is_ascii_digit())
}

fn is_month(s: &str) -> bool {
    matches!(s.parse::<u8>(), Ok(1..=12)) && s.len() == 2
}

/// The file a WordPress copy was made from, by its name: `cat-150x150.jpg`,
/// `cat-scaled.jpg`, `cat-rotated.jpg` and `cat-e1700000000000-300x200.jpg` all
/// come from `cat.jpg`. `None` when the name has no such suffix.
pub fn strip_variant_suffix(file: &str) -> Option<String> {
    let (dir, name) = match file.rfind('/') {
        Some(i) => (&file[..=i], &file[i + 1..]),
        None => ("", file),
    };
    let (mut stem, ext) = match name.rfind('.') {
        Some(i) if i > 0 => (&name[..i], &name[i..]),
        _ => (name, ""),
    };
    let original_len = stem.len();
    loop {
        let before = stem.len();
        if let Some(s) = strip_size(stem) {
            stem = s;
        }
        for suffix in ["-scaled", "-rotated"] {
            if let Some(s) = stem.strip_suffix(suffix) {
                stem = s;
            }
        }
        if let Some(s) = strip_edit(stem) {
            stem = s;
        }
        if stem.len() == before {
            break;
        }
    }
    (stem.len() != original_len && !stem.is_empty()).then(|| format!("{dir}{stem}{ext}"))
}

/// `name-300x200` → `name`.
fn strip_size(stem: &str) -> Option<&str> {
    let (head, size) = stem.rsplit_once('-')?;
    let (w, h) = size.split_once('x')?;
    let digits = |s: &str| !s.is_empty() && s.len() <= 5 && s.bytes().all(|b| b.is_ascii_digit());
    (digits(w) && digits(h) && !head.is_empty()).then_some(head)
}

/// `name-e1700000000000` (the media editor's timestamp suffix) → `name`.
fn strip_edit(stem: &str) -> Option<&str> {
    let (head, tail) = stem.rsplit_once("-e")?;
    (tail.len() >= 10 && tail.bytes().all(|b| b.is_ascii_digit()) && !head.is_empty())
        .then_some(head)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wxr::Meta;

    fn meta(key: &str, value: &str) -> Meta {
        Meta {
            key: key.into(),
            value: value.into(),
        }
    }

    #[test]
    fn strips_every_kind_of_copy_suffix() {
        for (copy, original) in [
            ("2024/03/cat-150x150.jpg", "2024/03/cat.jpg"),
            ("2024/03/cat-scaled.jpg", "2024/03/cat.jpg"),
            ("cat-rotated.jpeg", "cat.jpeg"),
            ("cat-e1700000000000.png", "cat.png"),
            ("cat-e1700000000000-300x200.png", "cat.png"),
            ("my-photo-2-1024x683.webp", "my-photo-2.webp"),
        ] {
            assert_eq!(
                strip_variant_suffix(copy).as_deref(),
                Some(original),
                "{copy}"
            );
        }
        for plain in [
            "cat.jpg",
            "2024/03/x-ray.jpg",
            "-150x150.jpg",
            "e-mail.png",
            "a-1x.jpg",
        ] {
            assert_eq!(strip_variant_suffix(plain), None, "{plain}");
        }
    }

    #[test]
    fn reads_sizes_original_and_backups_from_meta() {
        let item = Item {
            id: 5,
            attachment_url: "https://example.org/wp-content/uploads/2024/03/cat-scaled.jpg".into(),
            meta: vec![
                meta("_wp_attached_file", "2024/03/cat-scaled.jpg"),
                meta(
                    "_wp_attachment_metadata",
                    r#"a:3:{s:4:"file";s:22:"2024/03/cat-scaled.jpg";s:5:"sizes";a:2:{s:9:"thumbnail";a:1:{s:4:"file";s:15:"cat-150x150.jpg";}s:6:"medium";b:0;}s:14:"original_image";s:7:"cat.jpg";}"#,
                ),
                meta(
                    "_wp_attachment_backup_sizes",
                    r#"a:1:{s:9:"full-orig";a:1:{s:4:"file";s:13:"cat-orig.jpeg";}}"#,
                ),
            ],
            ..Item::default()
        };
        let (files, errors) = AttachmentFiles::from_item(&item);
        assert!(errors.is_empty());
        assert_eq!(files.attached_file, "2024/03/cat-scaled.jpg");
        assert_eq!(
            files.variants,
            [
                "2024/03/cat.jpg",
                "2024/03/cat-150x150.jpg",
                "2024/03/cat-orig.jpeg"
            ]
        );
        assert_eq!(
            files.uploads_base_url().as_deref(),
            Some("https://example.org/wp-content/uploads/")
        );
    }

    #[test]
    fn broken_metadata_is_reported_and_the_attached_file_kept() {
        let item = Item {
            id: 6,
            attachment_url: "https://example.org/wp-content/uploads/2020/01/dog.png".into(),
            meta: vec![meta("_wp_attachment_metadata", "a:1:{garbage")],
            ..Item::default()
        };
        let (files, errors) = AttachmentFiles::from_item(&item);
        assert_eq!(files.attached_file, "2020/01/dog.png");
        assert!(files.variants.is_empty());
        assert_eq!(errors.len(), 1);
        assert_eq!(errors[0].key, "_wp_attachment_metadata");
    }

    #[test]
    fn a_file_with_no_meta_is_found_by_its_year_and_month_folders() {
        let item = Item {
            id: 7,
            attachment_url: "https://site.files.wordpress.com/2012/06/cat.jpg".into(),
            ..Item::default()
        };
        let (files, errors) = AttachmentFiles::from_item(&item);
        assert!(errors.is_empty());
        assert_eq!(files.attached_file, "2012/06/cat.jpg");
        assert_eq!(
            files.uploads_base_url().as_deref(),
            Some("https://site.files.wordpress.com/")
        );
        let no_folders = Item {
            attachment_url: "https://example.org/media/cat.jpg".into(),
            ..item.clone()
        };
        assert_eq!(AttachmentFiles::from_item(&no_folders).0.attached_file, "");
        let not_a_month = Item {
            attachment_url: "https://example.org/2012/13/cat.jpg".into(),
            ..item
        };
        assert_eq!(AttachmentFiles::from_item(&not_a_month).0.attached_file, "");
    }

    #[test]
    fn uploads_base_handles_encoded_names_and_subfolder_installs() {
        let files = AttachmentFiles {
            id: 1,
            url: "https://example.org/blog/wp-content/uploads/2024/03/caf%C3%A9.jpg".into(),
            attached_file: "2024/03/café.jpg".into(),
            variants: vec![],
        };
        assert_eq!(
            files.uploads_base_url().as_deref(),
            Some("https://example.org/blog/wp-content/uploads/")
        );
    }
}
