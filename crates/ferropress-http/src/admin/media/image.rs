//! Image sniffing and the small naming helpers an upload needs. Pure functions: no
//! store, no request.

/// The `@vectorize` source (`Media.search`) for an item: the alt text is the primary
/// signal, the filename a weak fallback. Empty parts are dropped. Shared by upload
/// and the alt-text edit so the two can't drift.
pub(super) fn search_text(alt: &str, filename: &str) -> String {
    [alt, filename]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// Map a sniffed image type to its canonical `(mime_type, file extension)`, or `None`
/// for a format we don't serve. Deliberately a small web-image allow-list — anything
/// else (incl. SVG, which `imagesize` can't measure and which is an XSS vector when
/// served inline) is rejected rather than stored.
pub(super) fn image_mime_ext(kind: &imagesize::ImageType) -> Option<(&'static str, &'static str)> {
    use imagesize::ImageType;
    Some(match kind {
        ImageType::Jpeg => ("image/jpeg", "jpg"),
        ImageType::Png => ("image/png", "png"),
        ImageType::Gif => ("image/gif", "gif"),
        ImageType::Webp => ("image/webp", "webp"),
        ImageType::Bmp => ("image/bmp", "bmp"),
        ImageType::Tiff => ("image/tiff", "tiff"),
        _ => return None,
    })
}

/// A tidy, lowercase slug from a filename's stem. Media is served by id, so this is
/// display metadata only (`Media.slug` is `@indexed`, not `@unique`); `None` if the
/// stem has no slug-able characters.
pub(super) fn slugify_filename(filename: &str) -> Option<String> {
    // Drop any path prefix, then the extension, then slugify the stem.
    let stem = filename.rsplit(['/', '\\']).next().unwrap_or(filename);
    let stem = stem.rsplit_once('.').map_or(stem, |(s, _)| s);
    ferropress_core::slugify(stem)
}

#[cfg(test)]
mod tests {
    use super::slugify_filename;

    #[test]
    fn slugifies_filenames() {
        assert_eq!(
            slugify_filename("My Photo.JPG").as_deref(),
            Some("my-photo")
        );
        assert_eq!(
            slugify_filename("/tmp/a  b__c.png").as_deref(),
            Some("a-b-c")
        );
        assert_eq!(
            slugify_filename("C:\\Users\\me\\Sunset.webp").as_deref(),
            Some("sunset")
        );
        assert_eq!(
            slugify_filename("Café crème.jpg").as_deref(),
            Some("cafe-creme")
        );
        assert_eq!(slugify_filename("写真.png").as_deref(), Some("写真"));
        assert_eq!(slugify_filename("____.png"), None);
        assert_eq!(slugify_filename(""), None);
    }
}
