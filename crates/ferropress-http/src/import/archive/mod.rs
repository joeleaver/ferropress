//! An archive of the old site's `wp-content/uploads` folder, given beside an export
//! whose site no longer serves its files (`docs/import.md`, *An uploads archive*): a
//! zip, a tar.gz or a plain tar.
//!
//! It is untrusted input, and nothing of it is ever written under a name it gives:
//! the archive stays one unnamed temporary file ([`spool_file`]), an index says where
//! each file's bytes are in it, and a file is read out only when the import asks for
//! it. The rules:
//!
//! * At most [`Limits::entries`] entries, whose paths take at most
//!   [`Limits::index_bytes`]: the index is what is held in memory. Both are counted as
//!   the entries are read, never taken from what the archive declares.
//! * One file is inflated through the caller's cap, and all the files one import reads
//!   through [`Budget`], counting the bytes that really come out.
//! * An archive with a path that leaves its folder (absolute, a drive letter, `..`), or
//!   with an encrypted entry, is refused whole: no uploads folder makes one. A link is
//!   never followed: an attachment that is one is reported as unreadable.

mod tar;
#[cfg(test)]
mod tests;
mod zip;

use std::collections::HashMap;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::{Mutex, MutexGuard};

use unicode_normalization::UnicodeNormalization;

/// The largest archive taken. It is held on disk (never in memory) beside the site's
/// media, so this bounds the disk one upload may take. A larger uploads folder is
/// imported in several archives, one run each, or with the CLI's `--uploads-dir`.
pub const MAX_ARCHIVE_BYTES: u64 = 4 << 30;

/// What an archive may hold.
#[derive(Debug, Clone, Copy)]
pub(super) struct Limits {
    /// Files, folders and links listed.
    pub entries: usize,
    /// The bytes its list of entries takes (their paths and the format's own fields).
    pub index_bytes: u64,
    /// The bytes unpacked from it: by one import for a zip, and at once for a tar.gz.
    pub unpacked: u64,
}

pub(super) const LIMITS: Limits = Limits {
    entries: 200_000,
    index_bytes: 48 << 20,
    unpacked: 8 << 30,
};

/// Where a file's bytes are in the archive.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Member {
    /// As they are, at `offset` (a tar's).
    Plain { offset: u64, size: u64 },
    /// Behind a zip's local header at `header`.
    Zip(zip::Entry),
    /// Not readable, and why: "is a link".
    Refused(&'static str),
}

/// The unpacked bytes one import may still read from its archive.
#[derive(Debug)]
pub(super) struct Budget(Mutex<u64>);

impl Budget {
    pub fn new(bytes: u64) -> Self {
        Budget(Mutex::new(bytes))
    }

    fn left(&self) -> u64 {
        *self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn spend(&self, bytes: u64) {
        let mut left = self.0.lock().unwrap_or_else(|e| e.into_inner());
        *left = left.saturating_sub(bytes);
    }
}

/// An uploads archive, indexed: its files by their path under the uploads folder.
#[derive(Debug)]
pub struct UploadsArchive {
    file: Mutex<File>,
    members: HashMap<String, Member>,
}

/// Why an archive cannot be read.
#[derive(Debug)]
pub(super) enum Unusable {
    /// The archive itself: sending it again changes nothing.
    Refused(String),
    /// The disk it is unpacked to, which may have room later.
    Disk(io::Error),
}

impl From<String> for Unusable {
    fn from(why: String) -> Self {
        Unusable::Refused(why)
    }
}

/// An unnamed temporary file in `dir` (created if missing). It has no path, so nothing
/// can be left behind: the system frees it when it is closed, a crash or a kill
/// included.
pub(super) fn spool_file(dir: &Path) -> io::Result<File> {
    std::fs::create_dir_all(dir)?;
    tempfile::tempfile_in(dir)
}

impl UploadsArchive {
    /// Index the archive in `file`; a tar.gz is unpacked into another [`spool_file`] in
    /// `dir` first. The error says why it was refused.
    pub(super) fn open(file: File, dir: &Path) -> Result<Self, Unusable> {
        Self::open_within(file, dir, LIMITS)
    }

    fn open_within(mut file: File, dir: &Path, limits: Limits) -> Result<Self, Unusable> {
        let mut head = Vec::new();
        let unreadable = |e: io::Error| format!("the archive could not be read: {e}");
        file.seek(SeekFrom::Start(0)).map_err(unreadable)?;
        (&mut file)
            .take(tar::MAGIC_END as u64)
            .read_to_end(&mut head)
            .map_err(unreadable)?;
        let mut entries = Entries::new(limits);
        if zip::is_zip(&head) {
            zip::index(&mut file, &mut entries)?;
        } else if head.starts_with(&[0x1f, 0x8b]) {
            file = tar::gunzip(file, dir, limits.unpacked)?;
            tar::index(&mut file, &mut entries)?;
        } else if tar::is_tar(&head) {
            tar::index(&mut file, &mut entries)?;
        } else {
            return Err(
                "the file is not a zip or tar.gz archive; make one of the wp-content/uploads folder"
                    .to_owned()
                    .into(),
            );
        }
        let members = entries.under_uploads();
        if members.is_empty() {
            return Err("the archive holds no files".to_owned().into());
        }
        Ok(UploadsArchive {
            file: Mutex::new(file),
            members,
        })
    }

    /// How many files it holds.
    pub fn files(&self) -> usize {
        self.members.len()
    }

    /// The bytes it takes on disk: a tar.gz's, unpacked.
    pub(super) fn disk_bytes(&self) -> io::Result<u64> {
        Ok(self.lock().metadata()?.len())
    }

    /// Whether it lists `file` (`2024/03/cat.jpg`).
    pub(super) fn has(&self, file: &str) -> bool {
        self.member(file).is_some()
    }

    fn member(&self, file: &str) -> Option<&Member> {
        self.members.get(&key(file))
    }

    /// The bytes of `file`, its path under the uploads folder: at most `limit`, and at
    /// most what `budget` has left. `None` when the archive has no such file.
    pub(super) fn read(
        &self,
        file: &str,
        limit: usize,
        budget: &Budget,
    ) -> Option<Result<Vec<u8>, String>> {
        let member = self.member(file)?;
        Some(self.read_member(member, limit as u64, budget))
    }

    fn read_member(&self, member: &Member, limit: u64, budget: &Budget) -> Result<Vec<u8>, String> {
        let left = budget.left();
        let cap = limit.min(left);
        let mut bytes = Vec::new();
        let mut file = self.lock();
        let read = match member {
            Member::Refused(why) => return Err(format!("it {why}")),
            Member::Plain { offset, size } => file
                .seek(SeekFrom::Start(*offset))
                .and_then(|_| {
                    (&mut *file)
                        .take((*size).min(cap + 1))
                        .read_to_end(&mut bytes)
                })
                .map(|n| n as u64 == (*size).min(cap + 1)),
            Member::Zip(entry) => entry.read(&mut file, cap, &mut bytes),
        };
        drop(file);
        budget.spend(bytes.len() as u64);
        let whole = read.map_err(|e| e.to_string())?;
        if bytes.len() as u64 > cap {
            return Err(if cap < limit {
                format!(
                    "the files read from the archive come to more than {} GiB, the most one import unpacks",
                    LIMITS.unpacked >> 30
                )
            } else {
                format!("larger than {} MiB", limit >> 20)
            });
        }
        if !whole {
            return Err("its data is damaged or cut short".to_owned());
        }
        Ok(bytes)
    }

    fn lock(&self) -> MutexGuard<'_, File> {
        // Every read seeks first, so a panic elsewhere leaves nothing half-done here.
        self.file.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// A path as files are matched by: composed (NFC), since macOS archives names
/// decomposed while WordPress stores what the browser sent.
fn key(path: &str) -> String {
    path.nfc().collect()
}

/// The entries of an archive as they are read, under its [`Limits`].
struct Entries {
    limits: Limits,
    listed: usize,
    index_bytes: u64,
    files: Vec<(String, Member)>,
}

impl Entries {
    fn new(limits: Limits) -> Self {
        Entries {
            limits,
            listed: 0,
            index_bytes: 0,
            files: Vec::new(),
        }
    }

    /// Count one more entry, whose record takes `bytes` of the archive's list.
    fn count(&mut self, bytes: u64) -> Result<(), String> {
        self.listed += 1;
        if self.listed > self.limits.entries {
            return Err(format!(
                "the archive lists more than {} files and folders; split it into several, and import once with each",
                self.limits.entries
            ));
        }
        self.list(bytes)
    }

    /// Count `bytes` more of the archive's list.
    fn list(&mut self, bytes: u64) -> Result<(), String> {
        self.index_bytes += bytes;
        if self.index_bytes > self.limits.index_bytes {
            return Err(format!(
                "the archive's list of files takes more than {} MiB; split it into several, and import once with each",
                self.limits.index_bytes >> 20
            ));
        }
        Ok(())
    }

    /// Keep the file `name` (a folder is dropped). A path that leaves the folder it is
    /// in refuses the archive.
    fn add(&mut self, name: &str, member: Member) -> Result<(), String> {
        let name = name.replace('\\', "/");
        if let Some(why) = unsafe_path(&name) {
            return Err(format!("the archive was refused: its path {name:?} {why}"));
        }
        if name.ends_with('/') {
            return Ok(());
        }
        let path: Vec<&str> = name
            .split('/')
            .filter(|c| !c.is_empty() && *c != ".")
            .collect();
        if !path.is_empty() {
            self.files.push((key(&path.join("/")), member));
        }
        Ok(())
    }

    /// The files under the uploads folder, by their path in it. A path listed twice is
    /// its last entry, as unpacking the archive would leave it.
    fn under_uploads(self) -> HashMap<String, Member> {
        let root = uploads_root(self.files.iter().map(|(name, _)| name.as_str()));
        self.files
            .into_iter()
            .filter_map(|(name, member)| Some((name.strip_prefix(&root)?.to_owned(), member)))
            .collect()
    }
}

/// Why archive path `name` leaves the folder it would be unpacked into, if it does.
fn unsafe_path(name: &str) -> Option<&'static str> {
    let first = name.split('/').next().unwrap_or_default();
    if name.contains('\0') {
        Some("holds a NUL byte")
    } else if name.starts_with('/') {
        Some("is absolute")
    } else if first.len() == 2 && first.ends_with(':') {
        Some("starts with a drive letter")
    } else if name.split('/').any(|c| c == "..") {
        Some("climbs out of its folder with '..'")
    } else {
        None
    }
}

const WP_UPLOADS: &str = "wp-content/uploads/";
const UPLOADS: &str = "uploads/";

/// Where the uploads folder is in an archive of `names`, as a prefix: `wp-content/uploads/`
/// or `uploads/` at its top, nothing when the year folders are there, or a
/// `wp-content/uploads/` further down (a backup of the whole site). Nothing otherwise: a
/// site that keeps its uploads in one folder has no year folders to tell it by.
fn uploads_root<'a>(names: impl Iterator<Item = &'a str> + Clone) -> String {
    let year = |n: &str| {
        n.split_once('/')
            .is_some_and(|(top, _)| top.len() == 4 && top.bytes().all(|b| b.is_ascii_digit()))
    };
    if names.clone().any(|n| n.starts_with(WP_UPLOADS)) {
        return WP_UPLOADS.to_owned();
    }
    if names.clone().any(year) {
        return String::new();
    }
    if names.clone().any(|n| n.starts_with(UPLOADS)) {
        return UPLOADS.to_owned();
    }
    names
        .filter_map(|n| {
            let at = n.find(&format!("/{WP_UPLOADS}"))?;
            Some(&n[..at + 1 + WP_UPLOADS.len()])
        })
        .min_by_key(|root| (root.len(), *root))
        .unwrap_or_default()
        .to_owned()
}
