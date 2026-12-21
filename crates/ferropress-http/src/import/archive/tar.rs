//! A tar's entries, and a tar.gz unpacked to one.
//!
//! The `tar` crate reads the headers, in its raw mode: it would otherwise read a long
//! name (a GNU or PAX entry of any size) into memory whole.

use std::fs::File;
use std::io::{self, BufReader, Read, Seek, SeekFrom, Write};
use std::path::Path;

use ::tar::{Archive, EntryType, PaxExtensions};
use flate2::read::MultiGzDecoder;

use super::{Entries, Member, Unusable, spool_file};

/// Where the magic of a tar header ends: how much of a file tells what it is.
pub(super) const MAGIC_END: usize = 262;
/// The longest path (or PAX header) read for one entry.
const MAX_NAME_BYTES: u64 = 64 << 10;
/// What a header counts for in the list of entries, beside the path it gives.
const HEADER_COST: u64 = 48;

/// Whether a file starting with `head` is a tar.
pub(super) fn is_tar(head: &[u8]) -> bool {
    head.get(257..MAGIC_END) == Some(b"ustar")
}

fn damaged(e: impl std::fmt::Display) -> String {
    format!("the tar archive is damaged or incomplete: {e}")
}

/// Unpack the gzip `file` into a new temporary file in `dir`, at most `limit` bytes.
pub(super) fn gunzip(mut file: File, dir: &Path, limit: u64) -> Result<File, Unusable> {
    let refused = |why: String| Unusable::Refused(why);
    file.seek(SeekFrom::Start(0))
        .map_err(|e| refused(damaged(e)))?;
    let mut out = spool_file(dir).map_err(no_room)?;
    let mut unpacked = MultiGzDecoder::new(BufReader::new(file)).take(limit + 1);
    let mut buf = vec![0u8; 128 << 10];
    let mut total = 0u64;
    loop {
        let n = match unpacked.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(refused(damaged(e))),
        };
        total += n as u64;
        if total > limit {
            return Err(refused(format!(
                "the archive unpacks to more than {} GiB; split it into several, and import once with each",
                limit >> 30
            )));
        }
        out.write_all(&buf[..n]).map_err(no_room)?;
    }
    Ok(out)
}

fn no_room(e: io::Error) -> Unusable {
    Unusable::Disk(e)
}

/// Read the headers of the tar `file` into `entries`.
pub(super) fn index(file: &mut File, entries: &mut Entries) -> Result<(), String> {
    let len = file.seek(SeekFrom::End(0)).map_err(damaged)?;
    file.seek(SeekFrom::Start(0)).map_err(damaged)?;
    let mut archive = Archive::new(file);
    // The path the entries before a file give it, when it doesn't fit its header.
    let mut long_name: Option<String> = None;
    for entry in archive.entries_with_seek().map_err(damaged)?.raw(true) {
        let mut entry = entry.map_err(damaged)?;
        let kind = entry.header().entry_type();
        let size = entry.size();
        let extends = matches!(
            kind,
            EntryType::GNULongName
                | EntryType::GNULongLink
                | EntryType::XHeader
                | EntryType::XGlobalHeader
        );
        if extends {
            // Part of the entry that follows, not one itself.
            entries.list(HEADER_COST + size)?;
            if size > MAX_NAME_BYTES {
                return Err(damaged("one of its paths is too long"));
            }
            let mut data = Vec::new();
            entry.read_to_end(&mut data).map_err(damaged)?;
            match kind {
                EntryType::GNULongName => {
                    let end = data.iter().position(|b| *b == 0).unwrap_or(data.len());
                    long_name = Some(String::from_utf8_lossy(&data[..end]).into_owned());
                }
                EntryType::XHeader => {
                    if let Some(path) = pax_path(&data)? {
                        long_name = Some(path);
                    }
                }
                _ => {}
            }
            continue;
        }
        let name = match long_name.take() {
            // Its length was counted where it stood.
            Some(name) => {
                entries.count(HEADER_COST)?;
                name
            }
            None => {
                let name = String::from_utf8_lossy(&entry.path_bytes()).into_owned();
                entries.count(HEADER_COST + name.len() as u64)?;
                name
            }
        };
        if kind == EntryType::Directory {
            // Its path is held to the same rules as a file's, then dropped.
            entries.add(&format!("{name}/"), Member::Refused("is a folder"))?;
            continue;
        }
        let member = match kind {
            EntryType::Regular | EntryType::Continuous => {
                let offset = entry.raw_file_position();
                if offset.checked_add(size).is_none_or(|end| end > len) {
                    return Err(damaged("it was cut short"));
                }
                Member::Plain { offset, size }
            }
            // What follows its header is not its bytes as they were.
            EntryType::GNUSparse => return Err(sparse()),
            EntryType::Symlink | EntryType::Link => {
                Member::Refused("is a link, which is not followed")
            }
            _ => Member::Refused("is not an ordinary file"),
        };
        entries.add(&name, member)?;
    }
    Ok(())
}

fn sparse() -> String {
    "the archive was refused: it holds sparse files; make it without tar's --sparse (-S)".to_owned()
}

/// The `path` a PAX header gives the next entry. One that gives its size too is for a
/// file over 8 GiB, which no archive taken holds.
fn pax_path(data: &[u8]) -> Result<Option<String>, String> {
    let mut path = None;
    for record in PaxExtensions::new(data) {
        // A value with a line break in it does not read as records: skip what doesn't.
        let Ok(record) = record else { continue };
        match record.key_bytes() {
            b"path" => path = Some(String::from_utf8_lossy(record.value_bytes()).into_owned()),
            b"size" => return Err(damaged("one of its files is too large")),
            key if key.starts_with(b"GNU.sparse.") => return Err(sparse()),
            _ => {}
        }
    }
    Ok(path)
}
