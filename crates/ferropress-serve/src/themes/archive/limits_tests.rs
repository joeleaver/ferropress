//! The archive size limit holds every admissible theme, and the path limits behind it.

use std::io::{Cursor, Write};

use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

use super::tests::{MANIFEST_TOML, Raw, checks, minimal, raw_zip, refusal};
use super::*;
use crate::themes::assets::MAX_THEME_ASSET_BYTES;
use crate::themes::files::{MAX_PATH_BYTES, TREE_FILES, ThemeFiles};
use crate::themes::gate::MAX_TEXT_FILE_BYTES;

/// A name of exactly `len` bytes: `prefix`, then `a`s, then `suffix`.
fn name_of(len: usize, prefix: &str, suffix: &str) -> String {
    format!(
        "{prefix}{}{suffix}",
        "a".repeat(len - prefix.len() - suffix.len())
    )
}

/// The records of an archive listing the most entries, each with the longest name, written
/// by a real zip writer with ZIP64 records and deflate (which grows an empty file), leave room
/// for the most file bytes a theme can hold. These records come to about 13.9 MB, where the
/// old fixed allowance for them was 2 MiB.
#[test]
fn the_most_entries_with_the_longest_names_fit_beside_the_largest_theme() {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Deflated)
        .large_file(true);
    for i in 0..MAX_ARCHIVE_ENTRIES {
        let name = name_of(MAX_ARCHIVE_NAME_BYTES, &format!("{i:05}/"), ".png");
        zip.start_file(name, options).unwrap();
        zip.write_all(b"").unwrap();
    }
    zip.set_comment("c".repeat(usize::from(u16::MAX))).unwrap();
    let records = zip.finish().unwrap().into_inner().len();
    let theme_bytes = MAX_THEME_ASSET_BYTES as usize + TREE_FILES.len() * MAX_TEXT_FILE_BYTES;
    assert!(
        records + theme_bytes <= MAX_ARCHIVE_BYTES,
        "{records} bytes of records and {theme_bytes} of files exceed {MAX_ARCHIVE_BYTES}"
    );
}

/// A theme path of the longest length is admitted, from an archive and into a tree, and one
/// byte more is refused by both.
#[test]
fn the_longest_theme_path_is_admitted_and_one_byte_more_is_refused() {
    let longest = name_of(MAX_PATH_BYTES, "assets/", ".css");
    let mut entries = minimal("");
    entries.push(Raw::file(&longest, b"a{}"));
    let unpacked = unpack_theme(&raw_zip(&entries)).unwrap();
    assert!(unpacked.files.get(&longest).is_some());

    let over = name_of(MAX_PATH_BYTES + 1, "assets/", ".css");
    let mut entries = minimal("");
    entries.push(Raw::file(&over, b"a{}"));
    let r = refusal(&raw_zip(&entries));
    assert_eq!(checks(&r), ["zip-path"], "{}", r.message);
    let err = ThemeFiles::new([(over, b"a{}".to_vec())].into()).unwrap_err();
    assert!(err.contains("at most 512"), "{err}");
}

/// Finder's resource-fork twin of the longest path, in a folder of the longest name, is the
/// longest name packing a theme makes: it is ignored as usual. A longer entry name, even one
/// the tree would ignore, is refused before anything is read.
#[test]
fn the_longest_name_packing_makes_is_listed_and_a_longer_one_refused() {
    let folder = "f".repeat(255);
    let mut entries = minimal(&format!("{folder}/"));
    let path = name_of(MAX_PATH_BYTES, "assets/", ".css");
    let (dir, file) = path.rsplit_once('/').unwrap();
    let twin = format!("__MACOSX/{folder}/{dir}/._{file}");
    assert_eq!(twin.len(), MAX_ARCHIVE_NAME_BYTES);
    entries.push(Raw::file(&twin, b"fork"));
    let unpacked = unpack_theme(&raw_zip(&entries)).unwrap();
    assert_eq!(unpacked.ignored, std::slice::from_ref(&twin));
    assert_eq!(unpacked.files.get("theme.toml"), Some(MANIFEST_TOML));

    let mut entries = minimal("");
    entries.push(Raw::file(&format!("{twin}x"), b"x"));
    let r = refusal(&raw_zip(&entries));
    assert_eq!(checks(&r), ["zip-path"], "{}", r.message);
}
