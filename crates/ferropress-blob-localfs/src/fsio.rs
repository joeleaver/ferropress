//! Durable file primitives shared by the adapter: crash-safe replacement of a file, the
//! adapter's temp-file naming, advisory file locks, and the subtree walk.
//!
//! # Durability
//!
//! [`write_atomic`] is the only way the adapter puts bytes at a path. It writes a sibling
//! temp file, `fsync`s it, renames it over the target, then `fsync`s the directory (and,
//! for a directory it had to create, each new directory's parent). So after a power loss
//! the path holds either the old file or the complete new one, and a rename that returned
//! is not undone: never a zero-length or torn file, which for a cell would read as a plain
//! blob at version zero, and never a lost floor. Directory `fsync` is a Unix notion; on
//! other platforms the rename is atomic but its durability is left to the filesystem.

use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};

use ferropress_core::error::{CoreError, Result as CoreResult};

use crate::cell::{self, HEADER_LEN, Header};

pub(crate) fn io_err(e: io::Error) -> CoreError {
    CoreError::Store(e.to_string())
}

/// Whether a directory entry is one of the adapter's own temp files (see [`tmp_sibling`]).
pub(crate) fn is_tmp_name(name: &str) -> bool {
    name.starts_with('.') && name.ends_with(".tmp")
}

/// A temp-file path that is a sibling of `path` (same directory, so the rename that
/// follows stays within one filesystem and is atomic). The name carries a random token
/// drawn once per process and a per-process counter, so no two writers share one: not two
/// threads of this process, and not two processes, even on different hosts, where process
/// ids repeat. (The store itself is same-host only, see the crate docs; a unique temp name
/// keeps even a misconfigured shared directory from tearing one writer's file with
/// another's bytes.)
pub(crate) fn tmp_sibling(path: &Path) -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    static PROCESS: OnceLock<String> = OnceLock::new();
    let process = PROCESS.get_or_init(|| uuid::Uuid::new_v4().simple().to_string());
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "blob".to_owned());
    let tmp_name = format!(".{name}.{process}.{n}.tmp");
    match path.parent() {
        Some(parent) => parent.join(tmp_name),
        None => PathBuf::from(tmp_name),
    }
}

/// `fsync` the directory at `dir`, making the entries renamed or created in it durable.
#[cfg(unix)]
fn sync_dir(dir: &Path) -> CoreResult<()> {
    fs::File::open(dir)
        .and_then(|d| d.sync_all())
        .map_err(io_err)
}

/// Directories cannot be opened for `fsync` here; see the module docs.
#[cfg(not(unix))]
fn sync_dir(_dir: &Path) -> CoreResult<()> {
    Ok(())
}

/// Create `dir` and any missing ancestors, then `fsync` the parent of each directory
/// created, so the new directories survive a power loss along with what goes in them.
pub(crate) fn create_dirs_durably(dir: &Path) -> CoreResult<()> {
    let mut missing = Vec::new();
    let mut at = dir;
    while !at.exists() {
        missing.push(at.to_owned());
        match at.parent() {
            Some(parent) => at = parent,
            None => break,
        }
    }
    if missing.is_empty() {
        return Ok(());
    }
    fs::create_dir_all(dir).map_err(io_err)?;
    // `missing` runs leaf first; each created directory's parent now holds its entry.
    for created in missing.iter().rev() {
        if let Some(parent) = created.parent() {
            sync_dir(parent)?;
        }
    }
    Ok(())
}

/// Replace the file at `path` with `bytes`, crash-safely (module docs, "Durability").
pub(crate) fn write_atomic(path: &Path, bytes: &[u8]) -> CoreResult<()> {
    let parent = path
        .parent()
        .ok_or_else(|| CoreError::Store(format!("blob path {path:?} has no parent")))?;
    create_dirs_durably(parent)?;
    let tmp = tmp_sibling(path);
    let written = (|| {
        let mut file = fs::File::create(&tmp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        fs::rename(&tmp, path)
    })();
    if let Err(e) = written {
        let _ = fs::remove_file(&tmp);
        return Err(io_err(e));
    }
    sync_dir(parent)
}

/// Remove the file at `path` if there is one, durably.
pub(crate) fn remove_if_present(path: &Path) -> CoreResult<()> {
    match fs::remove_file(path) {
        Ok(()) => path.parent().map_or(Ok(()), sync_dir),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(io_err(e)),
    }
}

/// Run `op` holding an exclusive advisory lock on the file at `path` (flock on Unix,
/// `LockFileEx` on Windows). The lock is per open file, so it excludes other threads of
/// this process AND other processes.
pub(crate) fn locked<T>(path: &Path, op: impl FnOnce() -> CoreResult<T>) -> CoreResult<T> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(io_err)?;
    }
    let file = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(path)
        .map_err(io_err)?;
    let mut lock = fd_lock::RwLock::new(file);
    let _guard = lock.write().map_err(io_err)?;
    op()
}

/// Read the header of the file at `path`, or `None` if there is no file.
pub(crate) fn read_header(path: &Path) -> CoreResult<Option<Header>> {
    let mut file = match fs::File::open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(io_err(e)),
    };
    let mut prefix = Vec::with_capacity(HEADER_LEN);
    Read::by_ref(&mut file)
        .take(HEADER_LEN as u64)
        .read_to_end(&mut prefix)
        .map_err(io_err)?;
    cell::parse_header(&prefix).map(Some)
}

/// Read the whole file at `path`, or `None` if there is no file.
pub(crate) fn read_file(path: &Path) -> CoreResult<Option<Vec<u8>>> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(io_err(e)),
    }
}

/// One file found by [`cells_under`].
pub(crate) struct Found {
    pub(crate) path: PathBuf,
    /// The file's key: `base` plus its slash-delimited path below the walk's start.
    pub(crate) key: String,
    pub(crate) header: Header,
}

/// Every cell file in the subtree at `path` (a directory, a single file, or nothing)
/// whose key is `base`, with its key and header. Takes no lock: a file replaced during
/// the walk is read as either version, and one removed is simply gone. The adapter's own
/// temp files are skipped.
pub(crate) fn cells_under(path: &Path, base: &str) -> CoreResult<Vec<Found>> {
    let meta = match fs::metadata(path) {
        Ok(meta) => meta,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(io_err(e)),
    };
    if meta.is_file() {
        return Ok(read_header(path)?
            .map(|header| Found {
                path: path.to_owned(),
                key: base.to_owned(),
                header,
            })
            .into_iter()
            .collect());
    }
    let mut out = Vec::new();
    let mut dirs = vec![(path.to_owned(), base.to_owned())];
    while let Some((dir, dir_key)) = dirs.pop() {
        let entries = match fs::read_dir(&dir) {
            Ok(entries) => entries,
            // A directory emptied and removed under the walk.
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => return Err(io_err(e)),
        };
        for entry in entries {
            let entry = entry.map_err(io_err)?;
            let name = entry.file_name().to_string_lossy().into_owned();
            let child = entry.path();
            let key = format!("{dir_key}/{name}");
            if entry.file_type().map_err(io_err)?.is_dir() {
                dirs.push((child, key));
            } else if !is_tmp_name(&name)
                && let Some(header) = read_header(&child)?
            {
                out.push(Found {
                    path: child,
                    key,
                    header,
                });
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_atomic_write_creates_its_directories_and_leaves_no_temp_file() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("a/b/c.bin");
        write_atomic(&target, b"one").unwrap();
        write_atomic(&target, b"two").unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"two");
        let names: Vec<_> = fs::read_dir(dir.path().join("a/b"))
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names, vec![std::ffi::OsString::from("c.bin")]);
    }

    #[test]
    fn temp_names_are_unique_within_a_process() {
        let path = Path::new("x/page.html");
        assert_ne!(tmp_sibling(path), tmp_sibling(path));
        assert!(is_tmp_name(
            &tmp_sibling(path).file_name().unwrap().to_string_lossy()
        ));
    }

    /// Process ids repeat across hosts (a container's server is often pid 1), so the
    /// name must not rest on the pid: it carries a 128-bit random token instead.
    #[test]
    fn temp_names_carry_a_random_process_token_not_the_pid() {
        let name = tmp_sibling(Path::new("x/page.html"))
            .file_name()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        let token = name
            .strip_prefix(".page.html.")
            .and_then(|rest| rest.split('.').next())
            .unwrap();
        assert_eq!(token.len(), 32, "a whole v4 uuid, in {name:?}");
        assert!(token.bytes().all(|b| b.is_ascii_hexdigit()));
        assert_ne!(token, std::process::id().to_string());
    }
}
