//! Reading and writing theme archives, hostile ones included.

use std::io::Write;

use flate2::Compression;
use flate2::write::DeflateEncoder;

use super::*;
use crate::themes::assets::{MAX_ASSET_BYTES, MAX_ASSET_FILES};

/// A raw zip entry, written byte by byte so a test can say what no well-behaved writer would
/// (a `..` path, a duplicate name, a symlink, a header that lies about the size).
pub(super) struct Raw {
    name: Vec<u8>,
    data: Vec<u8>,
    /// Compression method: 0 stored, 8 deflated (`data` is then the deflated bytes).
    method: u16,
    /// The uncompressed size the headers claim.
    size: u32,
    crc: u32,
    /// Unix mode, in the high half of the external attributes.
    mode: u32,
    flags: u16,
}

impl Raw {
    pub(super) fn file(name: &str, data: &[u8]) -> Self {
        let mut crc = flate2::Crc::new();
        crc.update(data);
        Self {
            name: name.as_bytes().to_vec(),
            data: data.to_vec(),
            method: 0,
            size: data.len() as u32,
            crc: crc.sum(),
            mode: 0o100644,
            flags: 0,
        }
    }

    /// A deflated entry of `data` whose deflated bytes are `deflated`, as given.
    pub(super) fn deflated_as(name: &str, data: &[u8], deflated: Vec<u8>) -> Self {
        Self {
            data: deflated,
            method: 8,
            ..Self::file(name, data)
        }
    }

    /// A deflated entry whose headers claim `claimed` bytes, whatever `data` inflates to.
    fn deflated_claiming(name: &str, data: &[u8], claimed: u32) -> Self {
        let mut encoder = DeflateEncoder::new(Vec::new(), Compression::fast());
        encoder.write_all(data).unwrap();
        Self {
            data: encoder.finish().unwrap(),
            method: 8,
            size: claimed,
            ..Self::file(name, data)
        }
    }
}

/// A zip of `entries`, as given.
pub(super) fn raw_zip(entries: &[Raw]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut central = Vec::new();
    for e in entries {
        let offset = out.len() as u32;
        let header = |sig: u32, central: bool| {
            let mut h = Vec::new();
            h.extend(sig.to_le_bytes());
            if central {
                h.extend((3u16 << 8 | 20).to_le_bytes()); // made by: Unix
            }
            h.extend(20u16.to_le_bytes());
            h.extend(e.flags.to_le_bytes());
            h.extend(e.method.to_le_bytes());
            h.extend(0u32.to_le_bytes()); // time, date
            h.extend(e.crc.to_le_bytes());
            h.extend((e.data.len() as u32).to_le_bytes());
            h.extend(e.size.to_le_bytes());
            h.extend((e.name.len() as u16).to_le_bytes());
            h.extend(0u16.to_le_bytes()); // extra
            if central {
                h.extend(0u16.to_le_bytes()); // comment
                h.extend(0u16.to_le_bytes()); // disk
                h.extend(0u16.to_le_bytes()); // internal attributes
                h.extend((e.mode << 16).to_le_bytes());
                h.extend(offset.to_le_bytes());
            }
            h.extend(&e.name);
            h
        };
        out.extend(header(0x0403_4b50, false));
        out.extend(&e.data);
        central.extend(header(0x0201_4b50, true));
    }
    let start = out.len() as u32;
    out.extend(&central);
    out.extend(0x0605_4b50u32.to_le_bytes());
    out.extend([0u8; 4]);
    out.extend((entries.len() as u16).to_le_bytes());
    out.extend((entries.len() as u16).to_le_bytes());
    out.extend((central.len() as u32).to_le_bytes());
    out.extend(start.to_le_bytes());
    out.extend(0u16.to_le_bytes());
    out
}

pub(super) const MANIFEST_TOML: &[u8] = b"id = \"imported\"\nname = \"Imported\"\n";

pub(super) fn minimal(prefix: &str) -> Vec<Raw> {
    vec![
        Raw::file(&format!("{prefix}theme.toml"), MANIFEST_TOML),
        Raw::file(
            &format!("{prefix}base.html"),
            b"<html>{% block body %}{% endblock %}</html>",
        ),
        Raw::file(&format!("{prefix}assets/css/site.css"), b"body{}"),
    ]
}

pub(super) fn refusal(archive: &[u8]) -> ArchiveRefusal {
    unpack_theme(archive).expect_err("the archive is refused")
}

pub(super) fn checks(r: &ArchiveRefusal) -> Vec<&str> {
    r.problems.iter().map(|p| p.check.as_str()).collect()
}

#[test]
fn a_theme_at_the_top_unpacks_to_its_tree() {
    let mut entries = minimal("");
    entries.push(Raw::file("README.md", b"hello"));
    entries.push(Raw::file("assets/.DS_Store", b"x"));
    let unpacked = unpack_theme(&raw_zip(&entries)).unwrap();
    assert_eq!(unpacked.folder, None);
    let paths: Vec<_> = unpacked.files.paths().collect();
    assert_eq!(paths, ["assets/css/site.css", "base.html", "theme.toml"]);
    assert_eq!(unpacked.ignored, ["README.md", "assets/.DS_Store"]);
    assert_eq!(unpacked.files.get("theme.toml"), Some(MANIFEST_TOML));
}

#[test]
fn a_theme_nested_one_folder_deep_unpacks_and_finder_leftovers_are_ignored() {
    let mut entries = minimal("my-theme/");
    entries.push(Raw::file("__MACOSX/my-theme/._base.html", b"fork"));
    entries.push(Raw::file(".DS_Store", b"x"));
    let unpacked = unpack_theme(&raw_zip(&entries)).unwrap();
    assert_eq!(unpacked.folder.as_deref(), Some("my-theme"));
    assert!(unpacked.files.get("base.html").is_some());
    assert_eq!(
        unpacked.ignored,
        ["__MACOSX/my-theme/._base.html", ".DS_Store"]
    );
}

#[test]
fn a_theme_two_folders_deep_or_beside_another_folder_is_refused() {
    let r = refusal(&raw_zip(&minimal("outer/inner/")));
    assert_eq!(checks(&r), ["zip-layout"]);
    let mut entries = minimal("one/");
    entries.push(Raw::file("two/x.txt", b"x"));
    assert_eq!(checks(&refusal(&raw_zip(&entries))), ["zip-layout"]);
}

#[test]
fn a_theme_in_a_hidden_folder_or_too_deep_is_refused_saying_where_its_manifest_is() {
    let r = refusal(&raw_zip(&minimal(".my-theme/")));
    assert_eq!(checks(&r), ["zip-layout"]);
    assert!(
        r.message.contains("hidden folder \".my-theme\"") && r.message.contains("rename"),
        "{}",
        r.message
    );
    let r = refusal(&raw_zip(&minimal("outer/inner/")));
    assert!(
        r.message.contains("\"outer/inner/theme.toml\""),
        "{}",
        r.message
    );
    let r = refusal(&raw_zip(&[Raw::file("README.md", b"x")]));
    assert!(r.message.contains("has no theme.toml"), "{}", r.message);
}

#[test]
fn zip_slip_absolute_drive_and_backslash_paths_are_refused() {
    for bad in [
        "../evil.html",
        "assets/../../evil",
        "assets/x/../../../etc/passwd",
        "/etc/passwd",
        "C:/windows/x",
        "assets\\..\\x",
        "assets/a\0b",
    ] {
        let mut entries = minimal("");
        entries.push(Raw::file(bad, b"x"));
        let r = refusal(&raw_zip(&entries));
        assert_eq!(checks(&r), ["zip-path"], "{bad:?}: {}", r.message);
    }
}

#[test]
fn symlinks_are_refused_even_where_the_tree_would_ignore_them() {
    for path in ["assets/link.css", "README"] {
        let mut entries = minimal("");
        entries.push(Raw {
            mode: 0o120777,
            ..Raw::file(path, b"/etc/passwd")
        });
        assert_eq!(
            checks(&refusal(&raw_zip(&entries))),
            ["zip-symlink"],
            "{path}"
        );
    }
}

#[test]
fn encrypted_entries_are_refused() {
    let mut entries = minimal("");
    entries.push(Raw {
        flags: 1,
        ..Raw::file("assets/secret.css", b"x")
    });
    assert_eq!(checks(&refusal(&raw_zip(&entries))), ["zip-encrypted"]);
}

#[test]
fn duplicate_paths_are_refused() {
    let mut entries = minimal("");
    entries.push(Raw::file("base.html", b"<p>the other one</p>"));
    assert_eq!(checks(&refusal(&raw_zip(&entries))), ["zip-duplicate"]);
}

#[test]
fn paths_that_differ_only_in_case_or_put_a_file_where_a_folder_goes_are_refused() {
    let mut entries = minimal("");
    entries.push(Raw::file("assets/CSS/Site.css", b"x"));
    entries.push(Raw::file("assets/css/SITE.CSS", b"y"));
    let r = refusal(&raw_zip(&entries));
    assert!(checks(&r).contains(&"zip-case"), "{r:?}");

    let mut entries = minimal("");
    entries.push(Raw::file("assets/img", b"a file"));
    entries.push(Raw::file("assets/IMG/logo.svg", b"<svg/>"));
    let r = refusal(&raw_zip(&entries));
    assert_eq!(checks(&r), ["zip-collision"], "{r:?}");
}

#[test]
fn too_many_entries_are_refused_before_any_is_read() {
    let mut entries = minimal("");
    for i in 0..=MAX_ARCHIVE_ENTRIES {
        entries.push(Raw::file(&format!("junk/{i}"), b""));
    }
    assert_eq!(checks(&refusal(&raw_zip(&entries))), ["zip-entries"]);
}

#[test]
fn more_assets_than_a_theme_may_hold_are_refused() {
    let mut entries = minimal("");
    for i in 0..MAX_ASSET_FILES {
        entries.push(Raw::file(&format!("assets/{i}.txt"), b""));
    }
    assert_eq!(checks(&refusal(&raw_zip(&entries))), ["asset-count"]);
}

#[test]
fn a_bomb_is_stopped_at_its_cap_whatever_its_header_claims() {
    // 17 MiB of zeros deflate to a few KiB. Claiming 1 MiB (whose allowance holds those
    // few KiB), inflation stops past the claim (the zip reader holds an entry to its declared
    // size, and the cap backs it up).
    let zeros = vec![0u8; (MAX_ASSET_BYTES + (1 << 20)) as usize];
    let mut entries = minimal("");
    entries.push(Raw::deflated_claiming("assets/bomb.txt", &zeros, 1 << 20));
    let r = refusal(&raw_zip(&entries));
    assert_eq!(checks(&r), ["zip-read"], "{}", r.message);

    // Claiming 10 bytes, its few KiB in the archive are more than any writer takes for 10
    // bytes: refused before inflating.
    let mut entries = minimal("");
    entries.push(Raw::deflated_claiming("assets/bomb.txt", &zeros, 10));
    let r = refusal(&raw_zip(&entries));
    assert_eq!(checks(&r), ["zip-compression"], "{}", r.message);

    // Claiming its true size, it is refused from its header, before inflating.
    let mut entries = minimal("");
    entries.push(Raw::deflated_claiming(
        "assets/bomb.txt",
        &zeros,
        zeros.len() as u32,
    ));
    let r = refusal(&raw_zip(&entries));
    assert_eq!(checks(&r), ["asset-size"], "{}", r.message);

    // A template claiming its true size is refused from its header, before inflating.
    let mut entries = minimal("");
    entries[1] = Raw::deflated_claiming("base.html", &zeros[..2 << 20], 2 << 20);
    let r = refusal(&raw_zip(&entries));
    assert_eq!(checks(&r), ["text-size"], "{}", r.message);
}

#[test]
fn the_asset_total_is_counted_as_the_bytes_arrive() {
    // Five 15 MiB assets, each within the per-file cap, come to more than the 64 MiB total.
    let chunk = vec![0u8; 15 << 20];
    let mut entries = minimal("");
    for i in 0..5 {
        entries.push(Raw::deflated_claiming(
            &format!("assets/{i}.txt"),
            &chunk,
            chunk.len() as u32,
        ));
    }
    let r = refusal(&raw_zip(&entries));
    assert_eq!(checks(&r), ["asset-total"], "{}", r.message);
}

#[test]
fn a_header_that_understates_a_small_file_is_refused_as_unreadable() {
    let mut entries = minimal("");
    entries.push(Raw::deflated_claiming(
        "assets/x.css",
        b"body { color: red }",
        4,
    ));
    assert_eq!(checks(&refusal(&raw_zip(&entries))), ["zip-read"]);
}

#[test]
fn not_a_zip_is_refused() {
    assert_eq!(checks(&refusal(b"hello, not a zip")), ["zip-format"]);
}

#[test]
fn a_packed_tree_unpacks_to_the_same_bytes_and_packing_is_reproducible() {
    let png = [
        0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1a, b'\n', 0, 1, 2, 255, 254,
    ];
    let files: Vec<(&str, &[u8])> = vec![
        ("assets/img/logo.png", &png),
        ("base.html", b"<html></html>"),
        ("theme.toml", MANIFEST_TOML),
    ];
    let archive = pack(files.clone(), Some("imported"), "a comment").unwrap();
    assert_eq!(
        archive,
        pack(files.clone(), Some("imported"), "a comment").unwrap()
    );
    let unpacked = unpack_theme(&archive).unwrap();
    assert_eq!(unpacked.folder.as_deref(), Some("imported"));
    for (path, bytes) in files {
        assert_eq!(unpacked.files.get(path), Some(bytes), "{path}");
    }
}
