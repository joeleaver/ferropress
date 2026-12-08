//! Writing files into a zip archive: the export's files form.

use std::io::{Cursor, Write};

use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, DateTime, ZipWriter};

use crate::themes::gate::is_binary_asset;

/// Why an archive could not be written. Writing into memory fails only on what the zip
/// format itself cannot hold, which a theme within its limits never reaches.
#[derive(Debug)]
pub struct PackError(pub String);

impl std::fmt::Display for PackError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "writing the zip archive: {}", self.0)
    }
}

impl std::error::Error for PackError {}

/// A zip archive of `files` (`path → bytes`, in the order given), each under `folder/` when
/// `folder` is given, with archive comment `comment`.
///
/// The archive is reproducible: every entry has the same fixed time (1980-01-01, the zip
/// format's epoch) and mode `0644`, so the same files always give the same bytes. Images and
/// fonts, which are compressed formats already, are stored as they are; text is deflated.
pub fn pack<'a>(
    files: impl IntoIterator<Item = (&'a str, &'a [u8])>,
    folder: Option<&str>,
    comment: &str,
) -> Result<Vec<u8>, PackError> {
    let fail = |e: zip::result::ZipError| PackError(e.to_string());
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default()
        .last_modified_time(DateTime::default())
        .unix_permissions(0o644);
    for (path, bytes) in files {
        let method = if is_binary_asset(path) {
            CompressionMethod::Stored
        } else {
            CompressionMethod::Deflated
        };
        let name = match folder {
            Some(folder) => format!("{folder}/{path}"),
            None => path.to_owned(),
        };
        zip.start_file(name, options.compression_method(method))
            .map_err(fail)?;
        zip.write_all(bytes).map_err(|e| PackError(e.to_string()))?;
    }
    zip.set_comment(comment).map_err(fail)?;
    Ok(zip.finish().map_err(fail)?.into_inner())
}
