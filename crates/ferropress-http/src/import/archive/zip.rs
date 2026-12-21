//! A zip's central directory, and one entry's bytes.
//!
//! Read here rather than by the `zip` crate (which the theme archives use, a few MiB in
//! memory): that crate reserves memory for as many entries as the archive *says* it
//! has, up to its declared directory size, before a caller can look at either. An
//! uploads archive may be gigabytes, so a hostile one could claim enough to abort the
//! server. Here every entry is counted as it is read. Only what an uploads folder is
//! zipped with is read: stored and deflated entries, ZIP64 included.

use std::fs::File;
use std::io::{self, BufReader, Read, Seek, SeekFrom};

use flate2::Crc;
use flate2::read::DeflateDecoder;

use super::{Entries, Member};

const LOCAL_HEADER: u32 = 0x0403_4b50;
const DIRECTORY_HEADER: u32 = 0x0201_4b50;
const END_RECORD: u32 = 0x0605_4b50;
const END64_RECORD: u32 = 0x0606_4b50;
const END64_LOCATOR: u32 = 0x0706_4b50;

const LOCAL_HEADER_BYTES: usize = 30;
const DIRECTORY_HEADER_BYTES: usize = 46;
const END_BYTES: usize = 22;
const END64_BYTES: usize = 56;
const LOCATOR_BYTES: usize = 20;
/// The longest comment an archive can end with.
const MAX_COMMENT_BYTES: u64 = u16::MAX as u64;

/// ZIP64: the value is in the extra field.
const IN_EXTRA: u32 = u32::MAX;
const ZIP64_EXTRA: u16 = 0x0001;
/// Info-ZIP's UTF-8 name of an entry whose header holds a legacy one.
const UNICODE_PATH_EXTRA: u16 = 0x7075;

/// Compression methods.
const STORED: u16 = 0;
const DEFLATED: u16 = 8;
const AES: u16 = 99;
/// General-purpose flags: encrypted, strongly encrypted, directory encrypted.
const ENCRYPTED_FLAGS: u16 = 1 | 1 << 6 | 1 << 13;

/// Where an entry's data is, and what it should come to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Entry {
    /// Its local header, which its data follows.
    header: u64,
    compressed: u64,
    size: u64,
    crc: u32,
    deflated: bool,
}

/// Whether a file starting with `head` is a zip (an empty one is its end record alone).
pub(super) fn is_zip(head: &[u8]) -> bool {
    head.len() >= 4 && [LOCAL_HEADER, END_RECORD].contains(&u32_at(head, 0))
}

fn u16_at(b: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([b[at], b[at + 1]])
}

fn u32_at(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

fn u64_at(b: &[u8], at: usize) -> u64 {
    u64::from(u32_at(b, at)) | u64::from(u32_at(b, at + 4)) << 32
}

fn damaged(why: impl std::fmt::Display) -> String {
    format!("the zip archive is damaged or incomplete: {why}")
}

/// Where the central directory is, and how many entries it is said to list.
struct Directory {
    offset: u64,
    entries: u64,
    /// Whether the count is a ZIP64 one, which holds any number.
    wide: bool,
}

/// Read the central directory of `file` into `entries`.
pub(super) fn index(file: &mut File, entries: &mut Entries) -> Result<(), String> {
    let directory = find_directory(file)?;
    file.seek(SeekFrom::Start(directory.offset))
        .map_err(damaged)?;
    let mut reader = BufReader::new(file);
    let mut header = [0u8; DIRECTORY_HEADER_BYTES];
    let mut variable = Vec::new();
    let mut listed = 0u64;
    // As far as the list goes, not as far as the end record says: a tool without ZIP64
    // writes the count of more than 65,535 files with its upper bits cut off.
    loop {
        // There is always more to read here: the end record at least.
        reader.read_exact(&mut header[..4]).map_err(damaged)?;
        if u32_at(&header, 0) != DIRECTORY_HEADER {
            break;
        }
        listed += 1;
        reader.read_exact(&mut header[4..]).map_err(damaged)?;
        let name_len = usize::from(u16_at(&header, 28));
        let extra_len = usize::from(u16_at(&header, 30));
        let comment_len = usize::from(u16_at(&header, 32));
        let len = name_len + extra_len + comment_len;
        entries.count((DIRECTORY_HEADER_BYTES + len) as u64)?;
        variable.resize(len, 0);
        reader.read_exact(&mut variable).map_err(damaged)?;
        let raw_name = &variable[..name_len];
        let extra = &variable[name_len..name_len + extra_len];
        let name = entry_name(raw_name, extra);
        let member = member(&header, extra, &name)?;
        entries.add(&name, member)?;
    }
    // All of the count, or what 16 bits held of it: a list that is broken off by a
    // damaged entry must not pass for a short one.
    let agrees = if directory.wide {
        listed == directory.entries
    } else {
        listed >= directory.entries && (listed - directory.entries).is_multiple_of(1 << 16)
    };
    if !agrees {
        return Err(damaged("its list of files ends early"));
    }
    Ok(())
}

/// The entry the central directory's `header` and `extra` describe.
fn member(
    header: &[u8; DIRECTORY_HEADER_BYTES],
    extra: &[u8],
    name: &str,
) -> Result<Member, String> {
    let method = u16_at(header, 10);
    if u16_at(header, 8) & ENCRYPTED_FLAGS != 0 || method == AES {
        return Err(format!(
            "the archive was refused: {name:?} is encrypted; make one without a password"
        ));
    }
    // The upper half of the external attributes is the Unix mode, when a Unix tool
    // wrote the entry.
    if (u32_at(header, 38) >> 16) & 0o170_000 == 0o120_000 {
        return Ok(Member::Refused("is a link, which is not followed"));
    }
    let deflated = match method {
        STORED => false,
        DEFLATED => true,
        _ => {
            return Ok(Member::Refused(
                "is compressed in a way that is not supported (zip it with the usual deflate)",
            ));
        }
    };
    let mut wide = extra_field(extra, ZIP64_EXTRA)
        .unwrap_or_default()
        .as_chunks::<8>()
        .0
        .iter();
    let mut value = |at: usize| match u32_at(header, at) {
        IN_EXTRA => wide
            .next()
            .map(|v| u64_at(v, 0))
            .ok_or_else(|| damaged(format!("{name:?} has no ZIP64 sizes"))),
        v => Ok(u64::from(v)),
    };
    // In this order: the extra field holds those that are there one after another.
    let size = value(24)?;
    let compressed = value(20)?;
    let offset = value(42)?;
    Ok(Member::Zip(Entry {
        header: offset,
        compressed,
        size,
        crc: u32_at(header, 16),
        deflated,
    }))
}

/// The data of extra field `id`, if it is there.
fn extra_field(mut extra: &[u8], id: u16) -> Option<&[u8]> {
    while extra.len() >= 4 {
        let len = usize::from(u16_at(extra, 2));
        let data = extra.get(4..4 + len)?;
        if u16_at(extra, 0) == id {
            return Some(data);
        }
        extra = &extra[4 + len..];
    }
    None
}

/// An entry's name: Info-ZIP's Unicode one when it is there and still belongs to the
/// header's (its checksum says so), else the header's own as UTF-8. A name in an old
/// code page keeps its ASCII, and matches no file if it had more.
fn entry_name(raw: &[u8], extra: &[u8]) -> String {
    if let Some(field) = extra_field(extra, UNICODE_PATH_EXTRA)
        && field.len() > 5
        && field[0] == 1
        && u32_at(field, 1) == crc_of(raw)
        && let Ok(name) = std::str::from_utf8(&field[5..])
    {
        return name.to_owned();
    }
    String::from_utf8_lossy(raw).into_owned()
}

fn crc_of(bytes: &[u8]) -> u32 {
    let mut crc = Crc::new();
    crc.update(bytes);
    crc.sum()
}

/// Find the central directory from the end record: the last one whose comment runs to
/// the end of the file.
fn find_directory(file: &mut File) -> Result<Directory, String> {
    let len = file.seek(SeekFrom::End(0)).map_err(damaged)?;
    let tail_len = len.min(END_BYTES as u64 + MAX_COMMENT_BYTES);
    let tail_start = len - tail_len;
    file.seek(SeekFrom::Start(tail_start)).map_err(damaged)?;
    let mut tail = Vec::new();
    file.take(tail_len)
        .read_to_end(&mut tail)
        .map_err(damaged)?;
    let end = (0..=tail.len().saturating_sub(END_BYTES))
        .rev()
        .find(|&at| {
            tail.len() >= at + END_BYTES
                && u32_at(&tail, at) == END_RECORD
                && at + END_BYTES + usize::from(u16_at(&tail, at + 20)) == tail.len()
        })
        .ok_or_else(|| damaged("it has no end record (was it cut short?)"))?;
    let record = &tail[end..];
    let directory = Directory {
        entries: u64::from(u16_at(record, 10)),
        offset: u64::from(u32_at(record, 16)),
        wide: false,
    };
    let wide = u16_at(record, 10) == u16::MAX
        || u32_at(record, 12) == IN_EXTRA
        || u32_at(record, 16) == IN_EXTRA;
    let end = tail_start + end as u64;
    if wide && let Some(directory) = find_zip64_directory(file, end)? {
        return Ok(directory);
    }
    if u16_at(record, 4) != 0 || u16_at(record, 6) != 0 {
        return Err("the archive is one part of a split zip; make a single file".to_owned());
    }
    Ok(directory)
}

/// The ZIP64 end record's directory, when a locator stands just before the end record
/// at `end`.
fn find_zip64_directory(file: &mut File, end: u64) -> Result<Option<Directory>, String> {
    let Some(at) = end.checked_sub(LOCATOR_BYTES as u64) else {
        return Ok(None);
    };
    let mut locator = [0u8; LOCATOR_BYTES];
    file.seek(SeekFrom::Start(at)).map_err(damaged)?;
    file.read_exact(&mut locator).map_err(damaged)?;
    if u32_at(&locator, 0) != END64_LOCATOR {
        return Ok(None);
    }
    let mut record = [0u8; END64_BYTES];
    file.seek(SeekFrom::Start(u64_at(&locator, 8)))
        .map_err(damaged)?;
    file.read_exact(&mut record).map_err(damaged)?;
    if u32_at(&record, 0) != END64_RECORD {
        return Err(damaged("its ZIP64 end record is not where it says"));
    }
    Ok(Some(Directory {
        entries: u64_at(&record, 32),
        offset: u64_at(&record, 48),
        wide: true,
    }))
}

impl Entry {
    /// Read the entry's bytes into `out`, stopping one past `cap`. Whether they are
    /// whole: as many as it says, with its checksum (not looked at past `cap`).
    pub(super) fn read(&self, file: &mut File, cap: u64, out: &mut Vec<u8>) -> io::Result<bool> {
        let mut header = [0u8; LOCAL_HEADER_BYTES];
        file.seek(SeekFrom::Start(self.header))?;
        file.read_exact(&mut header)?;
        if u32_at(&header, 0) != LOCAL_HEADER {
            return Ok(false);
        }
        let skip = i64::from(u16_at(&header, 26)) + i64::from(u16_at(&header, 28));
        file.seek(SeekFrom::Current(skip))?;
        let data = file.take(self.compressed);
        if self.deflated {
            DeflateDecoder::new(data).take(cap + 1).read_to_end(out)?;
        } else {
            data.take(cap + 1).read_to_end(out)?;
        }
        let read = out.len() as u64;
        Ok(read > cap || (read == self.size && crc_of(out) == self.crc))
    }
}
