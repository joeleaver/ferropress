//! The archive size limit holds every archive the reader admits, the rules that make it so,
//! and the path limits behind it.

use std::io::{Cursor, Read, Write};

use flate2::Compression;
use flate2::write::DeflateEncoder;

use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

use super::limits::{END_RECORD_BYTES, ENTRY_RECORD_BYTES, IGNORED_BYTES};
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
    let archive = zip.finish().unwrap().into_inner();
    let records = archive.len();
    let allowed = MAX_ARCHIVE_ENTRIES * ENTRY_RECORD_BYTES + END_RECORD_BYTES;
    assert!(
        records <= allowed,
        "{records} bytes of records exceed the {allowed} the reader allows"
    );
    let theme_bytes = MAX_THEME_ASSET_BYTES as usize + TREE_FILES.len() * MAX_TEXT_FILE_BYTES;
    assert!(
        records + theme_bytes + IGNORED_BYTES <= MAX_ARCHIVE_BYTES,
        "{records} bytes of records and {theme_bytes} of files exceed {MAX_ARCHIVE_BYTES}"
    );
}

/// Bytes deflate cannot shrink, from a fixed seed.
fn noise(len: usize) -> Vec<u8> {
    let mut x: u64 = 0x9e37_79b9_7f4a_7c15;
    (0..len)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            (x >> 24) as u8
        })
        .collect()
}

/// `data` deflated in one block with the fixed codes, literals only: what a writer that
/// forces Huffman coding on bytes it cannot shrink writes.
fn fixed_codes(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let (mut acc, mut bits) = (0u64, 0u32);
    let mut put = |value: u64, n: u32, out: &mut Vec<u8>| {
        acc |= value << bits;
        bits += n;
        while bits >= 8 {
            out.push(acc as u8);
            acc >>= 8;
            bits -= 8;
        }
    };
    put(0b011, 3, &mut out); // final block, fixed codes
    let reversed = |code: u64, n: u32| code.reverse_bits() >> (64 - n);
    for &b in data {
        let (code, n) = if b < 144 {
            (0x30 + u64::from(b), 8)
        } else {
            (0x190 + u64::from(b) - 144, 9)
        };
        put(reversed(code, n), n, &mut out);
    }
    put(0, 7, &mut out); // end of block
    if bits > 0 {
        out.push(acc as u8);
    }
    out
}

fn inflated(deflated: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    flate2::read::DeflateDecoder::new(deflated)
        .read_to_end(&mut out)
        .expect("valid deflate");
    out
}

/// Each way a writer may pack bytes it cannot shrink fits [`limits::compressed_allowance`]:
/// stored blocks, the fixed codes forced on every byte (the longest, 9 bits, too), zlib at
/// any level, and zlib flushing every 4 KiB.
#[test]
fn every_way_a_writer_packs_a_file_fits_its_allowance() {
    for len in [0, 1, 143, 4096, 100_000, 1 << 20] {
        let data = noise(len);
        let mut ways: Vec<(&str, Vec<u8>)> = vec![
            ("fixed codes", fixed_codes(&data)),
            ("fixed codes, 9 bits each", fixed_codes(&vec![0xff; len])),
        ];
        for level in [0, 1, 6, 9] {
            let mut e = DeflateEncoder::new(Vec::new(), Compression::new(level));
            e.write_all(&data).unwrap();
            ways.push(("zlib", e.finish().unwrap()));
        }
        let mut e = DeflateEncoder::new(Vec::new(), Compression::fast());
        for chunk in data.chunks(4096) {
            e.write_all(chunk).unwrap();
            e.flush().unwrap();
        }
        ways.push(("zlib flushing every 4 KiB", e.finish().unwrap()));
        let allowed = limits::compressed_allowance(len as u64);
        for (way, packed) in ways {
            assert_eq!(inflated(&packed).len(), len, "{way}");
            assert!(
                packed.len() as u64 <= allowed,
                "{way}: {len} bytes packed into {}, over the allowance of {allowed}",
                packed.len()
            );
        }
    }
}

/// A file taking more than its allowance in the archive (empty stored blocks before its
/// data, as no zip tool writes) is refused before it is inflated.
#[test]
fn a_file_taking_more_than_any_writer_would_is_refused() {
    let data = b"body{color:red}";
    let mut padded = vec![0, 0, 0, 0xff, 0xff].repeat(200);
    let mut e = DeflateEncoder::new(Vec::new(), Compression::fast());
    e.write_all(data).unwrap();
    padded.extend(e.finish().unwrap());
    assert_eq!(inflated(&padded), data);
    let mut entries = minimal("");
    entries.push(Raw::deflated_as("assets/css/more.css", data, padded));
    let r = refusal(&raw_zip(&entries));
    assert_eq!(checks(&r), ["zip-compression"], "{}", r.message);
}

/// Files beside the theme are ignored up to [`limits::IGNORED_BYTES`] in all, and refused
/// past it, the largest named.
#[test]
fn files_beside_the_theme_past_their_budget_are_refused() {
    let mut entries = minimal("");
    entries.push(Raw::file("README.md", &vec![b'r'; IGNORED_BYTES - 1]));
    entries.push(Raw::file(".DS_Store", b"x"));
    assert!(unpack_theme(&raw_zip(&entries)).is_ok());
    entries.push(Raw::file("LICENSE", b"y"));
    let r = refusal(&raw_zip(&entries));
    assert_eq!(checks(&r), ["zip-extras"; 3], "{}", r.message);
    assert_eq!(r.problems[0].path.as_deref(), Some("README.md"));
}

/// Bytes outside the entries past what a zip tool writes for them (here, before the
/// archive) are refused.
#[test]
fn bytes_outside_the_files_past_the_records_allowance_are_refused() {
    let zip = raw_zip(&minimal(""));
    let allowed = 3 * ENTRY_RECORD_BYTES + END_RECORD_BYTES;
    let mut prefixed = vec![0u8; allowed];
    prefixed.extend(&zip);
    let r = refusal(&prefixed);
    assert_eq!(checks(&r), ["zip-records"], "{}", r.message);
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
