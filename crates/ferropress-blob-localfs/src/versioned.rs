//! The versioned-cell operations of the port, and the reads that honor them, over the
//! local filesystem.
//!
//! # Locks
//!
//! No operation holds a store-wide lock, and none holds a lock across a subtree walk:
//!
//!   * a **cell write** (`put_versioned`, and compaction's removals) holds the lock of the
//!     cell's *stripe*, one of [`STRIPES`] lock files under `.ferropress-blob/locks/`
//!     chosen by a fixed hash of the key (so every process picks the same one). Writes
//!     to different keys rarely share a stripe, and one cell's read-check-write is
//!     exclusive with every other write to that cell, from any process;
//!   * a **floor update** holds the floors lock (see `floors`) for one small file rewrite;
//!   * **reads** take no lock.
//!
//! A stripe lock is never held while taking the floors lock or another stripe lock, so the
//! locks cannot deadlock.
//!
//! # Why the compare-and-set holds without a store-wide lock
//!
//! A cell is *visible* iff it holds bytes and its version is at least the hide floor
//! covering it (see `floors`). Two invariants make every versioned operation behave as if
//! it ran alone:
//!
//!   1. **A cell's version never decreases.** Only a stripe-locked write replaces a cell
//!      file, and it does so only after reading the current version under the same lock.
//!      Compaction removes a cell only under its stripe lock, after re-reading it, and only
//!      when a floor at least as high as the cell already refuses every write it refused.
//!   2. **Floors never decrease.** A floor update reads, raises and replaces the floors
//!      file under the floors lock.
//!
//! A write reads the floors without a lock, so a floor can rise between that read and the
//! write's rename. The write then lands below the new hide floor, which reads hide, or
//! below the new refuse floor, which only ever stands in for tombstones that already
//! refused it (compaction raises the refuse floor before removing any tombstone, and a
//! write re-reads the cell under the stripe lock that the removal needs). Either way the
//! outcome is the one the write would have had if it had landed just before the floor
//! rose. So, at every key, the visible version never goes below a version a tombstone or
//! a floor already reached.
//!
//! The functions here block; the async port methods run each one on the blocking pool as a
//! single task.

use std::path::Path;

use ferropress_core::error::Result as CoreResult;
use ferropress_core::ports::{CellVersion, CellWrite, PrefixInvalidation};

use crate::cell::{self, Header};
use crate::floors::{Floors, META_DIR};
use crate::fsio::{self, cells_under, read_file, read_header, remove_if_present, write_atomic};

/// How many stripe locks cell writes are spread over.
const STRIPES: u64 = 64;

/// Run `op` holding the stripe lock of `key` (module docs, "Locks").
fn with_stripe<T>(root: &Path, key: &str, op: impl FnOnce() -> CoreResult<T>) -> CoreResult<T> {
    let lock = root
        .join(META_DIR)
        .join("locks")
        .join(format!("{:02}", stripe_of(key)));
    fsio::locked(&lock, op)
}

/// The stripe of `key`: FNV-1a, fixed across builds and platforms, so every process
/// sharing a root locks a key's cell through the same file.
fn stripe_of(key: &str) -> u64 {
    let hash = key.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |hash, b| {
        (hash ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3)
    });
    hash % STRIPES
}

/// Whether a file with `header` at `key` reads as a blob under `floors`.
fn visible(header: Header, key: &str, floors: &Floors) -> bool {
    !header.is_tombstone() && header.version() >= floors.hide_covering(key)
}

/// [`BlobStore::get`](ferropress_core::ports::BlobStore::get): the blob's bytes, or `None`
/// if there is none, it is tombstoned, or a floor hides it.
pub(crate) fn get(root: &Path, path: &Path, key: &str) -> CoreResult<Option<Vec<u8>>> {
    // The cell is read BEFORE the floors: a floor raised after the cell read but before
    // the floors read hides it (the read lands after the invalidation), and one raised
    // after both is an invalidation that comes after this read.
    let Some(file) = read_file(path)? else {
        return Ok(None);
    };
    let header = cell::parse_header(&file)?;
    if !visible(header, key, &Floors::load(root)?) {
        return Ok(None);
    }
    cell::decode(file)
}

/// [`BlobStore::exists`](ferropress_core::ports::BlobStore::exists).
pub(crate) fn exists(root: &Path, path: &Path, key: &str) -> CoreResult<bool> {
    let Some(header) = read_header(path)? else {
        return Ok(false);
    };
    Ok(visible(header, key, &Floors::load(root)?))
}

/// [`BlobStore::list_prefix`](ferropress_core::ports::BlobStore::list_prefix): every visible
/// key under the subtree, sorted. One walk, one floors read, on one blocking task.
pub(crate) fn list(root: &Path, path: &Path, prefix: &str) -> CoreResult<Vec<String>> {
    let found = cells_under(path, prefix)?;
    let floors = Floors::load(root)?;
    let mut keys: Vec<String> = found
        .into_iter()
        .filter(|f| visible(f.header, &f.key, &floors))
        .map(|f| f.key)
        .collect();
    keys.sort();
    Ok(keys)
}

/// [`BlobStore::put`](ferropress_core::ports::BlobStore::put): unconditional, durable.
pub(crate) fn put_plain(path: &Path, bytes: Vec<u8>) -> CoreResult<()> {
    write_atomic(path, &cell::encode_plain(bytes))
}

/// [`BlobStore::put_versioned`](ferropress_core::ports::BlobStore::put_versioned).
pub(crate) fn put(
    root: &Path,
    path: &Path,
    key: &str,
    version: CellVersion,
    write: CellWrite,
) -> CoreResult<bool> {
    with_stripe(root, key, || {
        let current = read_header(path)?;
        if current.is_some_and(|h| h.version() > version) {
            return Ok(false);
        }
        if version < Floors::load(root)?.refuse_covering(key) {
            // The refused write was newer than the cell (checked above), so the cell is
            // stale: remove it rather than leave it readable below a refuse floor.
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
///
/// One floor write; the cells it hides stay on disk until compaction removes them.
/// `Everything` and `OlderThanBounded` first walk the subtree without a lock for the highest version in it, then
/// decide the floor from it: every cell written before the call is found by the walk, which is all
/// the port promises (a write concurrent with the call is ordered either way).
pub(crate) fn invalidate_prefix(
    root: &Path,
    path: &Path,
    prefix: &str,
    how: PrefixInvalidation,
) -> CoreResult<CellVersion> {
    match how {
        PrefixInvalidation::OlderThan(version) => {
            Floors::update(root, |floors| floors.raise_hide(prefix, version))
        }
        PrefixInvalidation::Everything { newer_than } => {
            let highest_cell = highest_cell_under(path, prefix)?;
            Floors::update(root, |floors| {
                let highest = highest_cell
                    .max(newer_than)
                    .max(floors.highest_around(prefix));
                floors.raise_hide(prefix, highest.successor())
            })
        }
        PrefixInvalidation::OlderThanBounded {
            older_than,
            ceiling,
        } => {
            let highest_cell = highest_cell_under(path, prefix)?;
            Floors::update(root, |floors| {
                let highest = highest_cell.max(floors.highest_around(prefix));
                if highest > ceiling {
                    floors.raise_hide(prefix, highest.max(older_than).successor())
                } else {
                    floors.raise_hide(prefix, older_than)
                }
            })
        }
    }
}

/// The highest version of any cell under `prefix` (tombstones included), found by a walk
/// without a lock.
fn highest_cell_under(path: &Path, prefix: &str) -> CoreResult<CellVersion> {
    Ok(cells_under(path, prefix)?
        .iter()
        .map(|f| f.header.version())
        .max()
        .unwrap_or_default())
}

/// [`BlobStore::compact_tombstones`](ferropress_core::ports::BlobStore::compact_tombstones).
///
/// Walks without a lock, then: raises the refuse floor to the highest tombstone found below
/// `below`, and only after that removes each of those tombstones, re-read under its stripe
/// lock (module docs, invariant 1). Tombstones at or above `below` stay. Cells a hide floor
/// already hides are removed too, the same way: the hide floor refuses everything they
/// refused.
pub(crate) fn compact_tombstones(
    root: &Path,
    path: &Path,
    prefix: &str,
    below: CellVersion,
) -> CoreResult<()> {
    compact_observed(root, path, prefix, below, &mut |_| {})
}

/// [`compact_tombstones`], calling `removed` with each tombstone's key right after its
/// removal, once its stripe lock is released: the point where a write racing the
/// compaction finds neither the tombstone nor its lock, and only the floor refuses it.
pub(crate) fn compact_observed(
    root: &Path,
    path: &Path,
    prefix: &str,
    below: CellVersion,
    removed: &mut dyn FnMut(&str),
) -> CoreResult<()> {
    let found = cells_under(path, prefix)?;
    let floors = Floors::load(root)?;
    let mut tombstones = Vec::new();
    let mut hidden = Vec::new();
    for f in found {
        if f.header.version() < floors.hide_covering(&f.key) {
            hidden.push(f);
        } else if f.header.is_tombstone() && f.header.version() < below {
            tombstones.push(f);
        }
    }
    if let Some(highest) = tombstones.iter().map(|f| f.header.version()).max() {
        Floors::update(root, |floors| floors.raise_refuse(prefix, highest))?;
        for f in &tombstones {
            with_stripe(root, &f.key, || match read_header(&f.path)? {
                Some(h) if h.is_tombstone() && h.version() <= highest => remove_if_present(&f.path),
                _ => Ok(()),
            })?;
            removed(&f.key);
        }
    }
    for f in &hidden {
        // Hide floors only rise, so a cell still at the version found is still hidden.
        with_stripe(root, &f.key, || match read_header(&f.path)? {
            Some(h) if h == f.header => remove_if_present(&f.path),
            _ => Ok(()),
        })?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stripes_are_stable_and_spread() {
        assert_eq!(stripe_of("prerender/a.json"), stripe_of("prerender/a.json"));
        // FNV-1a of the empty key is the offset basis; pinning it pins the hash.
        assert_eq!(stripe_of(""), 0xcbf2_9ce4_8422_2325 % STRIPES);
        let used: std::collections::HashSet<u64> = (0..1000)
            .map(|i| stripe_of(&format!("prerender/p{i}.json")))
            .collect();
        assert_eq!(used.len() as u64, STRIPES, "every stripe gets keys");
    }
}
