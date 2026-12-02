//! The versioned-cell operations of the port, over the local filesystem.
//!
//! Every versioned operation runs under one exclusive advisory lock on
//! `<root>/.ferropress-blob/lock` (flock on Unix, `LockFileEx` on Windows). The lock is per
//! open file, so it serializes these operations between threads of one process AND between
//! processes, which is what lets several servers share one blob root. Plain reads take no
//! lock: every change a versioned operation makes to a cell file is a single rename or
//! unlink, so a reader sees the old file or the new one.
//!
//! Prefix floors live in `<root>/.ferropress-blob/floors`, one line per prefix
//! (`<version as 32 hex digits> <prefix as hex>`), rewritten whole (temp file + rename) under
//! the lock. Their number is bounded by the distinct prefixes ever invalidated, a small fixed
//! set for the serve cache; a floor dominated by a new floor on an ancestor is dropped.
//!
//! The functions here are blocking; the async port methods run them on the blocking pool.

use std::collections::BTreeMap;
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use ferropress_core::error::{CoreError, Result as CoreResult};
use ferropress_core::ports::{CellVersion, CellWrite, PrefixInvalidation};

use crate::cell::{self, HEADER_LEN, Header};
use crate::{is_tmp_name, tmp_sibling};

/// The reserved top-level directory holding the lock and the floors. `resolve` rejects any
/// key that starts with it, so no blob can ever collide with it.
pub(crate) const META_DIR: &str = ".ferropress-blob";
const LOCK_FILE: &str = "lock";
const FLOORS_FILE: &str = "floors";

fn io_err(e: io::Error) -> CoreError {
    CoreError::Store(e.to_string())
}

/// Run `op` holding the store-wide exclusive lock.
fn locked<T>(root: &Path, op: impl FnOnce() -> CoreResult<T>) -> CoreResult<T> {
    let meta = root.join(META_DIR);
    fs::create_dir_all(&meta).map_err(io_err)?;
    let file = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(meta.join(LOCK_FILE))
        .map_err(io_err)?;
    let mut lock = fd_lock::RwLock::new(file);
    let _guard = lock.write().map_err(io_err)?;
    op()
}

/// The floors set on prefixes, keyed by normalized prefix (`a/b`, no trailing slash).
struct Floors(BTreeMap<String, CellVersion>);

impl Floors {
    fn path(root: &Path) -> PathBuf {
        root.join(META_DIR).join(FLOORS_FILE)
    }

    fn load(root: &Path) -> CoreResult<Self> {
        let text = match fs::read_to_string(Self::path(root)) {
            Ok(text) => text,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Self(BTreeMap::new())),
            Err(e) => return Err(io_err(e)),
        };
        let mut floors = BTreeMap::new();
        for line in text.lines().filter(|l| !l.is_empty()) {
            let parsed = line.split_once(' ').and_then(|(version, prefix)| {
                let version = u128::from_str_radix(version, 16).ok()?;
                Some((unhex(prefix)?, CellVersion(version)))
            });
            let Some((prefix, version)) = parsed else {
                return Err(CoreError::Store(format!(
                    "malformed blob floor line {line:?}"
                )));
            };
            floors.insert(prefix, version);
        }
        Ok(Self(floors))
    }

    fn save(&self, root: &Path) -> CoreResult<()> {
        let mut text = String::new();
        for (prefix, version) in &self.0 {
            text.push_str(&format!("{:032x} {}\n", version.0, hex(prefix)));
        }
        write_atomic(&Self::path(root), text.as_bytes())
    }

    /// The highest floor on `key` itself or on any prefix containing it.
    fn covering(&self, key: &str) -> CellVersion {
        self.0
            .iter()
            .filter(|(prefix, _)| contains(prefix, key))
            .map(|(_, v)| *v)
            .max()
            .unwrap_or_default()
    }

    /// The highest floor on any prefix strictly inside `prefix`.
    fn highest_within(&self, prefix: &str) -> CellVersion {
        self.0
            .iter()
            .filter(|(p, _)| p.as_str() != prefix && contains(prefix, p))
            .map(|(_, v)| *v)
            .max()
            .unwrap_or_default()
    }

    /// Raise the floor on `prefix` to at least `version`, dropping floors inside it that it
    /// now dominates. Returns the floor set on `prefix`.
    fn raise(&mut self, prefix: &str, version: CellVersion) -> CellVersion {
        let floor = self.0.get(prefix).copied().unwrap_or_default().max(version);
        self.0
            .retain(|p, v| p.as_str() == prefix || !contains(prefix, p) || *v > floor);
        self.0.insert(prefix.to_owned(), floor);
        floor
    }
}

/// Whether the segment-aligned subtree `prefix` contains `key`.
fn contains(prefix: &str, key: &str) -> bool {
    key == prefix
        || key
            .strip_prefix(prefix)
            .is_some_and(|rest| rest.starts_with('/'))
}

fn hex(s: &str) -> String {
    s.bytes().map(|b| format!("{b:02x}")).collect()
}

fn unhex(s: &str) -> Option<String> {
    let bytes = s
        .as_bytes()
        .chunks(2)
        .map(|pair| match pair {
            [hi, lo] => u8::from_str_radix(std::str::from_utf8(&[*hi, *lo]).ok()?, 16).ok(),
            _ => None,
        })
        .collect::<Option<Vec<u8>>>()?;
    String::from_utf8(bytes).ok()
}

/// Read the header of the file at `path`, or `None` if there is no file.
pub(crate) fn read_header(path: &Path) -> CoreResult<Option<Header>> {
    let mut file = match fs::File::open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(io_err(e)),
    };
    let mut prefix = Vec::with_capacity(HEADER_LEN);
    file.by_ref()
        .take(HEADER_LEN as u64)
        .read_to_end(&mut prefix)
        .map_err(io_err)?;
    cell::parse_header(&prefix).map(Some)
}

/// Write `bytes` to `path` through a sibling temp file and a rename.
fn write_atomic(path: &Path, bytes: &[u8]) -> CoreResult<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(io_err)?;
    }
    let tmp = tmp_sibling(path);
    fs::write(&tmp, bytes).map_err(io_err)?;
    fs::rename(&tmp, path).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        io_err(e)
    })
}

fn remove_if_present(path: &Path) -> CoreResult<()> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(io_err(e)),
    }
}

/// Every cell file in the subtree at `path` (a directory, a single file, or nothing), with
/// its header. The adapter's own temp files are skipped.
fn cells_under(path: &Path) -> CoreResult<Vec<(PathBuf, Header)>> {
    let meta = match fs::metadata(path) {
        Ok(meta) => meta,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(io_err(e)),
    };
    if meta.is_file() {
        return Ok(read_header(path)?
            .map(|h| (path.to_owned(), h))
            .into_iter()
            .collect());
    }
    let mut out = Vec::new();
    let mut dirs = vec![path.to_owned()];
    while let Some(dir) = dirs.pop() {
        for entry in fs::read_dir(&dir).map_err(io_err)? {
            let entry = entry.map_err(io_err)?;
            let child = entry.path();
            if entry.file_type().map_err(io_err)?.is_dir() {
                dirs.push(child);
            } else if !is_tmp_name(&entry.file_name().to_string_lossy()) {
                // A file removed between the listing and the read is simply gone.
                if let Some(header) = read_header(&child)? {
                    out.push((child, header));
                }
            }
        }
    }
    Ok(out)
}

/// [`BlobStore::put_versioned`](ferropress_core::ports::BlobStore::put_versioned).
pub(crate) fn put(
    root: &Path,
    path: &Path,
    key: &str,
    version: CellVersion,
    write: CellWrite,
) -> CoreResult<bool> {
    locked(root, || {
        let current = read_header(path)?;
        if current.is_some_and(|h| h.version() > version) {
            return Ok(false);
        }
        if version < Floors::load(root)?.covering(key) {
            if current.is_some() {
                remove_if_present(path)?;
            }
            return Ok(false);
        }
        write_atomic(path, &cell::encode(version, write))?;
        Ok(true)
    })
}

/// [`BlobStore::invalidate_prefix`](ferropress_core::ports::BlobStore::invalidate_prefix).
pub(crate) fn invalidate_prefix(
    root: &Path,
    path: &Path,
    prefix: &str,
    how: PrefixInvalidation,
) -> CoreResult<CellVersion> {
    locked(root, || {
        let mut floors = Floors::load(root)?;
        let cells = cells_under(path)?;
        let floor = match how {
            PrefixInvalidation::OlderThan(version) => {
                for (cell_path, header) in &cells {
                    if header.version() < version {
                        remove_if_present(cell_path)?;
                    }
                }
                version
            }
            PrefixInvalidation::Everything { newer_than } => {
                let highest = cells
                    .iter()
                    .map(|(_, h)| h.version())
                    .chain([
                        newer_than,
                        floors.covering(prefix),
                        floors.highest_within(prefix),
                    ])
                    .max()
                    .unwrap_or_default();
                for (cell_path, _) in &cells {
                    remove_if_present(cell_path)?;
                }
                highest.successor()
            }
        };
        let floor = floors.raise(prefix, floor);
        floors.save(root)?;
        Ok(floor)
    })
}

/// [`BlobStore::compact_tombstones`](ferropress_core::ports::BlobStore::compact_tombstones).
pub(crate) fn compact_tombstones(root: &Path, path: &Path, prefix: &str) -> CoreResult<()> {
    locked(root, || {
        let mut highest = None;
        for (cell_path, header) in cells_under(path)? {
            if header.is_tombstone() {
                remove_if_present(&cell_path)?;
                highest = highest.max(Some(header.version()));
            }
        }
        // The floor is raised only after every tombstone it replaces is gone, all under the
        // lock: no versioned write can see a removed tombstone without the floor.
        if let Some(highest) = highest {
            let mut floors = Floors::load(root)?;
            floors.raise(prefix, highest);
            floors.save(root)?;
        }
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_prefix_contains_itself_and_its_subtree_only() {
        assert!(contains("a/b", "a/b"));
        assert!(contains("a/b", "a/b/c"));
        assert!(!contains("a/b", "a/bc"));
        assert!(!contains("a/b", "a"));
    }

    #[test]
    fn prefixes_round_trip_through_hex_whatever_they_hold() {
        let odd = "a b/new\nline/é";
        assert_eq!(unhex(&hex(odd)).as_deref(), Some(odd));
        assert_eq!(unhex("abc"), None);
    }

    #[test]
    fn raising_a_floor_drops_the_floors_it_dominates() {
        let mut floors = Floors(BTreeMap::new());
        floors.raise("a/b/c", CellVersion(5));
        floors.raise("a/b/d", CellVersion(50));
        assert_eq!(floors.raise("a/b", CellVersion(10)), CellVersion(10));
        assert!(!floors.0.contains_key("a/b/c"), "dominated floor dropped");
        assert_eq!(
            floors.covering("a/b/d/x"),
            CellVersion(50),
            "higher floor kept"
        );
        assert_eq!(floors.covering("a/b/c/x"), CellVersion(10));
        assert_eq!(floors.covering("a/bc"), CellVersion::ZERO);
        assert_eq!(
            floors.raise("a/b", CellVersion(3)),
            CellVersion(10),
            "never lowers"
        );
    }
}
