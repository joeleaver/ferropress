//! Reading uploads archives: the roots they come with, and what a hostile one tries.

use std::io::Write;

use ::zip::CompressionMethod;
use ::zip::write::{SimpleFileOptions, ZipWriter};
use flate2::Compression;
use flate2::write::GzEncoder;

use super::*;

const MIB: usize = 1 << 20;

fn open_with(bytes: &[u8], limits: Limits) -> Result<UploadsArchive, String> {
    let dir = tempfile::tempdir().unwrap();
    let mut file = spool_file(dir.path()).unwrap();
    file.write_all(bytes).unwrap();
    UploadsArchive::open_within(file, dir.path(), limits).map_err(|e| match e {
        Unusable::Refused(why) => why,
        Unusable::Disk(e) => panic!("the disk: {e}"),
    })
}

fn open(bytes: &[u8]) -> Result<UploadsArchive, String> {
    open_with(bytes, LIMITS)
}

fn read(archive: &UploadsArchive, file: &str) -> Option<Result<Vec<u8>, String>> {
    archive.read(file, MIB, &Budget::new(u64::MAX))
}

fn zip_as(files: &[(&str, &[u8])], options: SimpleFileOptions) -> Vec<u8> {
    let mut zip = ZipWriter::new(io::Cursor::new(Vec::new()));
    for (name, bytes) in files {
        zip.start_file(*name, options).unwrap();
        zip.write_all(bytes).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

fn zip_of(files: &[(&str, &[u8])]) -> Vec<u8> {
    zip_as(files, SimpleFileOptions::default())
}

/// A tar entry with its name written as given: the crate's own setter refuses the
/// paths the tests need.
fn tar_entry(out: &mut Vec<u8>, name: &str, kind: ::tar::EntryType, data: &[u8]) {
    let mut header = ::tar::Header::new_gnu();
    header.as_old_mut().name[..name.len()].copy_from_slice(name.as_bytes());
    header.set_entry_type(kind);
    header.set_mode(0o644);
    header.set_size(data.len() as u64);
    header.set_cksum();
    out.extend_from_slice(header.as_bytes());
    out.extend_from_slice(data);
    out.resize(out.len().next_multiple_of(512), 0);
}

fn tar_of(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut out = Vec::new();
    for (name, data) in files {
        tar_entry(&mut out, name, ::tar::EntryType::Regular, data);
    }
    out.resize(out.len() + 1024, 0);
    out
}

fn gz(bytes: &[u8]) -> Vec<u8> {
    let mut gz = GzEncoder::new(Vec::new(), Compression::fast());
    gz.write_all(bytes).unwrap();
    gz.finish().unwrap()
}

#[test]
fn files_are_found_whatever_folder_the_archive_starts_at() {
    for root in [
        "",
        "./",
        "uploads/",
        "wp-content/uploads/",
        "site/public/wp-content/uploads/",
    ] {
        let cat = format!("{root}2024/03/cat.jpg");
        let old = format!("{root}logo.png");
        let files: [(&str, &[u8]); 2] = [(&cat, b"cat"), (&old, b"logo")];
        for bytes in [zip_of(&files), tar_of(&files), gz(&tar_of(&files))] {
            let archive = open(&bytes).unwrap_or_else(|e| panic!("{root:?}: {e}"));
            assert_eq!(archive.files(), 2, "{root:?}");
            assert_eq!(read(&archive, "2024/03/cat.jpg"), Some(Ok(b"cat".to_vec())));
            assert_eq!(read(&archive, "logo.png"), Some(Ok(b"logo".to_vec())));
            assert!(read(&archive, "2024/03/dog.jpg").is_none());
        }
    }
}

#[test]
fn a_site_without_year_folders_is_matched_by_its_plain_names() {
    let archive = open(&zip_of(&[("cat.jpg", b"cat"), ("shop/dog.jpg", b"dog")])).unwrap();
    assert!(archive.has("cat.jpg") && archive.has("shop/dog.jpg"));
}

/// A plugin's own `uploads/` folder inside the uploads folder is not its root.
#[test]
fn year_folders_at_the_top_are_the_uploads_folder() {
    let archive = open(&zip_of(&[("uploads/x.jpg", b"x"), ("2024/01/a.jpg", b"a")])).unwrap();
    assert!(archive.has("2024/01/a.jpg") && archive.has("uploads/x.jpg"));
}

#[test]
fn names_match_composed_or_decomposed_and_with_windows_separators() {
    let archive = open(&zip_of(&[("2024\\03\\cafe\u{301}.jpg", b"x")])).unwrap();
    assert!(archive.has("2024/03/caf\u{e9}.jpg"));
}

#[test]
fn a_path_that_leaves_the_folder_refuses_the_archive() {
    for bad in [
        "../evil.jpg",
        "2024/../../evil.jpg",
        "/etc/passwd",
        "C:/evil.jpg",
        "..\\evil.jpg",
    ] {
        let files: [(&str, &[u8]); 2] = [("2024/03/cat.jpg", b"cat"), (bad, b"evil")];
        // The zip writer cleans some names, so the bad one is patched in.
        let clean = "x".repeat(bad.len());
        let mut zip = zip_of(&[files[0], (&clean, b"evil")]);
        while let Some(at) = zip.windows(clean.len()).position(|w| w == clean.as_bytes()) {
            zip[at..at + bad.len()].copy_from_slice(bad.as_bytes());
        }
        for bytes in [zip, tar_of(&files)] {
            let e = open(&bytes).expect_err(bad);
            assert!(e.contains("refused"), "{bad}: {e}");
        }
    }
    // A folder's path is held to it too.
    let mut tar = Vec::new();
    tar_entry(&mut tar, "../out", ::tar::EntryType::Directory, b"");
    assert!(open(&tar).unwrap_err().contains("refused"));
}

#[test]
fn a_link_is_listed_and_never_followed() {
    let mut zip = ZipWriter::new(io::Cursor::new(Vec::new()));
    zip.add_symlink(
        "2024/03/cat.jpg",
        "/etc/passwd",
        SimpleFileOptions::default(),
    )
    .unwrap();
    let zip = zip.finish().unwrap().into_inner();
    let mut tar = Vec::new();
    tar_entry(&mut tar, "2024/03/cat.jpg", ::tar::EntryType::Symlink, b"");
    let mut hard = Vec::new();
    tar_entry(&mut hard, "2024/03/cat.jpg", ::tar::EntryType::Link, b"");
    for bytes in [zip, tar, hard] {
        let archive = open(&bytes).unwrap();
        let e = read(&archive, "2024/03/cat.jpg").unwrap().unwrap_err();
        assert!(e.contains("link"), "{e}");
    }
}

#[test]
fn an_encrypted_archive_is_refused() {
    // Each is only a field of the directory here: its method (AES), or a flag.
    let mut aes = zip_of(&[("2024/03/cat.jpg", b"cat")]);
    let at = directory_at(&aes);
    aes[at + 10] = 99;
    let mut old = zip_of(&[("2024/03/cat.jpg", b"cat")]);
    let at = directory_at(&old);
    old[at + 8] |= 1;
    for bytes in [aes, old] {
        let e = open(&bytes).unwrap_err();
        assert!(e.contains("encrypted"), "{e}");
    }
}

fn directory_at(zip: &[u8]) -> usize {
    zip.windows(4).position(|w| w == b"PK\x01\x02").unwrap()
}

/// A size the archive gives is not believed: what comes out is counted.
#[test]
fn a_file_larger_than_it_says_is_stopped_at_the_limit() {
    let big = vec![0u8; 4 * MIB];
    let mut zip = zip_of(&[("2024/03/bomb.jpg", &big)]);
    assert!(zip.len() < MIB / 10, "it compresses to nothing");
    let at = directory_at(&zip);
    zip[at + 24..at + 28].copy_from_slice(&10u32.to_le_bytes());
    let archive = open(&zip).unwrap();
    let budget = Budget::new(u64::MAX);
    let e = archive
        .read("2024/03/bomb.jpg", MIB, &budget)
        .unwrap()
        .unwrap_err();
    assert!(e.contains("larger than 1 MiB"), "{e}");
    assert_eq!(u64::MAX - budget.left(), MIB as u64 + 1, "read no further");
    // Within the limit, its size is still wrong.
    let e = archive
        .read("2024/03/bomb.jpg", 8 * MIB, &budget)
        .unwrap()
        .unwrap_err();
    assert!(e.contains("damaged"), "{e}");
}

#[test]
fn an_import_unpacks_no_more_than_its_budget() {
    let zip = zip_of(&[("2024/a.jpg", &[1; 600]), ("2024/b.jpg", &[2; 600])]);
    let archive = open(&zip).unwrap();
    let budget = Budget::new(1000);
    assert!(archive.read("2024/a.jpg", MIB, &budget).unwrap().is_ok());
    let e = archive
        .read("2024/b.jpg", MIB, &budget)
        .unwrap()
        .unwrap_err();
    assert!(e.contains("one import unpacks"), "{e}");
}

#[test]
fn a_file_exactly_at_the_limit_is_read() {
    let data = vec![7u8; 1000];
    for bytes in [
        zip_of(&[("2024/a.jpg", &data)]),
        tar_of(&[("2024/a.jpg", &data)]),
    ] {
        let archive = open(&bytes).unwrap();
        let at = |limit| {
            archive
                .read("2024/a.jpg", limit, &Budget::new(1 << 30))
                .unwrap()
        };
        assert_eq!(at(1000), Ok(data.clone()));
        assert!(at(999).is_err());
    }
}

#[test]
fn entries_their_list_and_the_unpacked_size_are_bounded() {
    let files: Vec<(String, &[u8])> = (0..20)
        .map(|i| (format!("2024/{i}.jpg"), &b"x"[..]))
        .collect();
    let files: Vec<(&str, &[u8])> = files.iter().map(|(n, d)| (n.as_str(), *d)).collect();
    let few = Limits {
        entries: 19,
        ..LIMITS
    };
    let short = Limits {
        index_bytes: 500,
        ..LIMITS
    };
    for bytes in [zip_of(&files), tar_of(&files), gz(&tar_of(&files))] {
        assert!(open(&bytes).is_ok());
        assert!(open_with(&bytes, few).unwrap_err().contains("more than 19"));
        assert!(
            open_with(&bytes, short)
                .unwrap_err()
                .contains("list of files")
        );
    }
    let small = Limits {
        unpacked: 4096,
        ..LIMITS
    };
    let bomb = gz(&vec![0u8; 4 * MIB]);
    assert!(
        open_with(&bomb, small)
            .unwrap_err()
            .contains("unpacks to more than")
    );
}

/// An end record claiming more entries than there are is damage, not memory.
#[test]
fn a_zip_that_claims_entries_it_does_not_have_is_refused() {
    let mut zip = zip_of(&[("2024/a.jpg", b"a")]);
    let end = zip.len() - 22;
    zip[end + 10..end + 12].copy_from_slice(&60_000u16.to_le_bytes());
    assert!(open(&zip).unwrap_err().contains("damaged"));
}

/// macOS writes no ZIP64 record: past 65,535 files its count starts again at 0.
#[test]
fn a_zip_with_more_files_than_its_count_can_say_is_read_whole() {
    let names: Vec<String> = (0..65_538).map(|i| format!("2024/{i}.jpg")).collect();
    let files: Vec<(&str, &[u8])> = names.iter().map(|n| (n.as_str(), &b"x"[..])).collect();
    let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    let mut zip = zip_as(&files, stored);
    // The writer's ZIP64 record goes: its size and offset are what the plain one says.
    let end = zip.len() - 22;
    let wide = end - 20 - 56;
    let (size, offset) = (wide + 40, wide + 48);
    zip.copy_within(size..size + 4, end + 12);
    zip.copy_within(offset..offset + 4, end + 16);
    zip.drain(wide..end);
    let end = wide;
    let say = |zip: &mut Vec<u8>, count: u16| {
        zip[end + 8..end + 10].copy_from_slice(&count.to_le_bytes());
        zip[end + 10..end + 12].copy_from_slice(&count.to_le_bytes());
    };
    say(&mut zip, 2);
    let archive = open(&zip).unwrap();
    assert_eq!(archive.files(), 65_538);
    assert_eq!(
        read(&archive, "2024/65537.jpg"),
        Some(Ok(b"x".to_vec())),
        "its last file"
    );
    // Any other count is a list broken off partway.
    say(&mut zip, 3);
    let broken = open(&zip).map(|a| a.files());
    assert!(broken.unwrap_err().contains("damaged"));
}

#[test]
fn a_zip64_archive_is_read() {
    // Large-file entries, and a ZIP64 end record in place of the plain one's numbers.
    let options = SimpleFileOptions::default()
        .large_file(true)
        .compression_method(CompressionMethod::Stored);
    let mut zip = zip_as(&[("2024/a.jpg", b"abc")], options);
    let end = zip.len() - 22;
    let directory = directory_at(&zip) as u64;
    let mut wide = Vec::new();
    wide.extend_from_slice(b"PK\x06\x06");
    wide.extend_from_slice(&44u64.to_le_bytes());
    wide.extend_from_slice(&[45, 0, 45, 0]);
    wide.extend_from_slice(&[0; 8]);
    wide.extend_from_slice(&1u64.to_le_bytes());
    wide.extend_from_slice(&1u64.to_le_bytes());
    wide.extend_from_slice(&(end as u64 - directory).to_le_bytes());
    wide.extend_from_slice(&directory.to_le_bytes());
    wide.extend_from_slice(b"PK\x06\x07");
    wide.extend_from_slice(&[0; 4]);
    wide.extend_from_slice(&(end as u64).to_le_bytes());
    wide.extend_from_slice(&1u32.to_le_bytes());
    let mut last = zip.split_off(end);
    last[8..20].fill(0xff);
    zip.extend(wide);
    zip.extend(last);
    let archive = open(&zip).unwrap();
    assert_eq!(read(&archive, "2024/a.jpg"), Some(Ok(b"abc".to_vec())));
}

#[test]
fn long_tar_names_are_read_in_both_formats() {
    let long = format!("2024/03/{}.jpg", "n".repeat(150));
    let mut gnu = ::tar::Builder::new(Vec::new());
    let mut header = ::tar::Header::new_gnu();
    header.set_size(3);
    header.set_mode(0o644);
    gnu.append_data(&mut header, &long, &b"abc"[..]).unwrap();
    let gnu = gnu.into_inner().unwrap();

    let mut pax = ::tar::Builder::new(Vec::new());
    pax.append_pax_extensions([("path", long.as_bytes())])
        .unwrap();
    let mut pax = pax.into_inner().unwrap();
    pax.truncate(1024);
    tar_entry(
        &mut pax,
        "2024/03/short.jpg",
        ::tar::EntryType::Regular,
        b"abc",
    );
    for bytes in [gnu, pax] {
        let archive = open(&bytes).unwrap();
        assert_eq!(archive.files(), 1);
        assert_eq!(read(&archive, &long), Some(Ok(b"abc".to_vec())));
    }
}

/// The headers that carry a file's long name or its times are not files.
#[test]
fn tar_headers_about_a_file_do_not_count_as_files() {
    let mut pax = Vec::new();
    for name in ["2024/a.jpg", "2024/b.jpg"] {
        let mut about = ::tar::Builder::new(Vec::new());
        about
            .append_pax_extensions([("mtime", &b"1700000000.5"[..])])
            .unwrap();
        pax.extend_from_slice(&about.into_inner().unwrap()[..1024]);
        tar_entry(&mut pax, name, ::tar::EntryType::Regular, b"abc");
    }
    let two = Limits {
        entries: 2,
        ..LIMITS
    };
    assert_eq!(open_with(&pax, two).unwrap().files(), 2);
}

#[test]
fn a_tar_of_sparse_files_is_refused_saying_so() {
    let mut old = Vec::new();
    tar_entry(&mut old, "2024/a.jpg", ::tar::EntryType::GNUSparse, b"abc");
    let mut pax = ::tar::Builder::new(Vec::new());
    pax.append_pax_extensions([("GNU.sparse.name", &b"2024/a.jpg"[..])])
        .unwrap();
    let mut pax = pax.into_inner().unwrap();
    pax.truncate(1024);
    tar_entry(&mut pax, "2024/x/a.jpg", ::tar::EntryType::Regular, b"abc");
    for bytes in [old, pax] {
        let e = open(&bytes).unwrap_err();
        assert!(e.contains("--sparse"), "{e}");
    }
}

#[test]
fn what_is_no_archive_of_files_is_refused() {
    let whole = zip_of(&[("2024/a.jpg", &[5; 3000])]);
    for (bytes, says) in [
        (b"<rss>".to_vec(), "not a zip"),
        (Vec::new(), "not a zip"),
        (zip_of(&[]), "no files"),
        (whole[..whole.len() - 30].to_vec(), "damaged"),
        (
            tar_of(&[("2024/a.jpg", &[5; 3000])])[..2000].to_vec(),
            "damaged",
        ),
        (gz(&[5; 3000])[..20].to_vec(), "damaged"),
    ] {
        let e = open(&bytes).unwrap_err();
        assert!(e.contains(says), "{says}: {e}");
    }
}

#[test]
fn damaged_data_is_said_and_the_rest_still_read() {
    let mut zip = zip_as(
        &[("2024/a.jpg", b"aaaaaaaa"), ("2024/b.jpg", b"bbbbbbbb")],
        SimpleFileOptions::default().compression_method(CompressionMethod::Stored),
    );
    let at = zip.windows(8).position(|w| w == b"aaaaaaaa").unwrap();
    zip[at] = b'x';
    let archive = open(&zip).unwrap();
    assert!(
        read(&archive, "2024/a.jpg")
            .unwrap()
            .unwrap_err()
            .contains("damaged")
    );
    assert_eq!(read(&archive, "2024/b.jpg"), Some(Ok(b"bbbbbbbb".to_vec())));
}
