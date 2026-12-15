//! The Site files screen's pure rules: the upload form's own check (the same path and
//! size rules the server runs, from `ferropress_core::site_files`), and the labels.

use ferropress_core::site_files::{FILE_FIELD, MAX_FILE_BYTES, PATH_FIELD, validate_path};

use crate::api::{Rejection, SiteFileRow};

/// The fields the upload form marks; a refusal naming another (or none) shows above it.
pub(super) const FIELDS: [&str; 2] = [PATH_FIELD, FILE_FIELD];

/// The address a picked file gets until the user types one: its own name at the root.
pub(super) fn default_path(filename: &str) -> String {
    format!("/{filename}")
}

/// The file already served at `path` (as typed), if any.
pub(super) fn file_at<'a>(path: &str, rows: &'a [SiteFileRow]) -> Option<&'a SiteFileRow> {
    let path = validate_path(path).ok()?;
    rows.iter().find(|r| r.path == path)
}

/// Check an upload before it is sent: the path is a valid file path, the file fits, and a
/// file already at the path is replaced only when the user said so. The normalized path
/// to send, or the refusal on its field. (The server also checks the bytes are UTF-8 for
/// a text type, and that nothing else on the site holds the path.)
pub(super) fn check(
    path: &str,
    file_size: Option<u64>,
    replace: bool,
    rows: &[SiteFileRow],
) -> Result<String, Rejection> {
    let refuse = |field: &str, message: String| Rejection {
        message,
        field: Some(field.to_owned()),
    };
    let Some(size) = file_size else {
        return Err(refuse(FILE_FIELD, "Choose a file to upload.".to_owned()));
    };
    if size > MAX_FILE_BYTES as u64 {
        return Err(refuse(
            FILE_FIELD,
            format!(
                "The file is too large (at most {}).",
                super::super::media_upload::human_size(MAX_FILE_BYTES as u64)
            ),
        ));
    }
    let path = validate_path(path).map_err(|e| refuse(e.field, e.message))?;
    if !replace && rows.iter().any(|r| r.path == path) {
        return Err(refuse(
            PATH_FIELD,
            format!(
                "A site file is already served at {path}. Tick \u{201C}Replace\u{201D} to put this one in its place."
            ),
        ));
    }
    Ok(path)
}

/// The short type a row shows: the extension, upper-cased (`HTML`, `JS`).
pub(super) fn type_label(path: &str) -> String {
    path.rsplit_once('.')
        .map(|(_, ext)| ext.to_ascii_uppercase())
        .unwrap_or_default()
}

/// "1 file" / "3 files".
pub(super) fn count_label(n: usize) -> String {
    if n == 1 {
        "1 file".to_owned()
    } else {
        format!("{n} files")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(id: u64, path: &str) -> SiteFileRow {
        SiteFileRow {
            id,
            path: path.to_owned(),
            ..SiteFileRow::default()
        }
    }

    #[test]
    fn an_upload_is_checked_before_it_is_sent() {
        let rows = vec![row(1, "/tool.html")];
        assert_eq!(
            check("tool.js", Some(10), false, &rows),
            Ok("/tool.js".to_owned())
        );
        let no_file = check("/a.txt", None, false, &rows).unwrap_err();
        assert_eq!(no_file.field.as_deref(), Some(FILE_FIELD));
        let too_big = check("/a.txt", Some(MAX_FILE_BYTES as u64 + 1), false, &rows).unwrap_err();
        assert_eq!(too_big.field.as_deref(), Some(FILE_FIELD));
        assert!(check("/a.txt", Some(MAX_FILE_BYTES as u64), false, &rows).is_ok());
        let bad = check("/tool.php", Some(1), false, &rows).unwrap_err();
        assert_eq!(bad.field.as_deref(), Some(PATH_FIELD));
        let taken = check(" tool.html", Some(1), false, &rows).unwrap_err();
        assert_eq!(taken.field.as_deref(), Some(PATH_FIELD));
        assert!(taken.message.contains("/tool.html"), "{}", taken.message);
        assert_eq!(
            check("tool.html", Some(1), true, &rows),
            Ok("/tool.html".to_owned())
        );
    }

    #[test]
    fn the_file_at_a_typed_path_is_found_as_the_server_would() {
        let rows = vec![row(1, "/tool.html"), row(2, "/a/b.css")];
        assert_eq!(file_at("tool.html", &rows).map(|r| r.id), Some(1));
        assert_eq!(file_at(" /a/b.css ", &rows).map(|r| r.id), Some(2));
        assert_eq!(file_at("/other.html", &rows), None);
        assert_eq!(file_at("not a path", &rows), None);
    }

    #[test]
    fn labels() {
        assert_eq!(default_path("tool.html"), "/tool.html");
        assert_eq!(type_label("/.well-known/security.txt"), "TXT");
        assert_eq!(type_label("/tool.html"), "HTML");
        assert_eq!(count_label(1), "1 file");
        assert_eq!(count_label(0), "0 files");
    }
}
