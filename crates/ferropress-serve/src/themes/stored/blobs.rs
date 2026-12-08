//! File bodies as content-addressed blobs in the `BlobStore` (`themes/objects/<sha256>`,
//! `docs/design/theme-editing.md`, section 2.2), and their reference counts (`ThemeObject`,
//! section 11.8).
//!
//! The writer's protocol: a transaction that adds or drops references to blobs changes each
//! blob's `ThemeObject` row in the same commit, every update guarded on the row's current
//! `refs` (the store has no increment) and on it not being `deleting`. Only after that
//! commit are the bytes written, and a blob already stored is not written again. A writer
//! that meets a `deleting` row waits for the sweep to remove it, then creates a new one.

use std::collections::{BTreeMap, BTreeSet};

use ferropress_core::error::CoreError;
use ferropress_core::ports::{BlobKey, BlobStore};
use ferropress_core::query::{Compare, FilterSpec};
use ferropress_core::store::RhypeStore;
use ferropress_core::txn::{Guard, GuardValue};
use ferropress_core::value::{FieldMap, Value};

use super::commit::{Plan, Role};
use super::error::{Result, StoredThemeError};
use super::records::{OBJECT_TYPE, ObjectRef, s, type_name};
use super::tree::{Tree, TreeEntry, sha256_hex};
use crate::themes::files::ThemeFiles;

/// Where theme blobs live in the `BlobStore`.
pub const OBJECTS_PREFIX: &str = "themes/objects";

/// The blob key of the bytes whose SHA-256 is `sha256`.
pub fn blob_key(sha256: &str) -> BlobKey {
    BlobKey(format!("{OBJECTS_PREFIX}/{sha256}"))
}

/// The change to each blob's reference count when a row naming `removed` goes away and a
/// row naming `added` appears (either may be absent). Blobs both name are unchanged.
pub(super) fn ref_deltas(removed: Option<&Tree>, added: Option<&Tree>) -> BTreeMap<String, i64> {
    ref_deltas_of(
        removed.map(Tree::blobs).unwrap_or_default(),
        added.map(Tree::blobs).unwrap_or_default(),
    )
}

/// The change to each blob's reference count when a row naming the blobs `removed` goes
/// away and a row naming `added` appears (a draft names more than its tree:
/// `Draft::blobs`). Blobs both name are unchanged.
pub(super) fn ref_deltas_of(
    removed: BTreeSet<&str>,
    added: BTreeSet<&str>,
) -> BTreeMap<String, i64> {
    let mut deltas: BTreeMap<String, i64> = BTreeMap::new();
    for sha in removed {
        *deltas.entry(sha.to_owned()).or_default() -= 1;
    }
    for sha in added {
        *deltas.entry(sha.to_owned()).or_default() += 1;
    }
    deltas.retain(|_, d| *d != 0);
    deltas
}

/// What staging the reference counts found.
pub(super) enum Staged {
    /// Every count change is in the plan.
    Ready,
    /// This blob's row is being deleted by the sweep: wait for it to go, then plan again.
    Deleting(String),
}

/// The `ThemeObject` row of `sha256`, if any.
pub(super) async fn find_object(store: &dyn RhypeStore, sha256: &str) -> Result<Option<ObjectRef>> {
    let rows = store
        .filter(FilterSpec {
            type_name: type_name(OBJECT_TYPE),
            field: "sha256".to_owned(),
            op: Compare::Eq,
            value: s(sha256),
            limit: Some(1),
        })
        .await?;
    rows.first().map(ObjectRef::from_row).transpose()
}

/// Add each count change in `deltas` to `plan`, guarded per the module docs.
pub(super) async fn stage_refs(
    store: &dyn RhypeStore,
    plan: &mut Plan,
    deltas: &BTreeMap<String, i64>,
) -> Result<Staged> {
    for (sha, delta) in deltas {
        match find_object(store, sha).await? {
            Some(row) if row.deleting => return Ok(Staged::Deleting(sha.clone())),
            Some(row) => {
                let refs = row.refs.checked_add_signed(*delta).ok_or_else(|| {
                    StoredThemeError::corrupt(format!(
                        "blob {sha} has {} references; moving them by {delta} leaves no valid count",
                        row.refs
                    ))
                })?;
                plan.update_if(
                    Role::Object,
                    OBJECT_TYPE,
                    row.id,
                    FieldMap::from([("refs".to_owned(), Value::U64(refs))]),
                    Guard::field_eq("refs", GuardValue::U64(row.refs))
                        .and_eq("deleting", GuardValue::Bool(false)),
                );
            }
            None if *delta > 0 => {
                plan.create(
                    Role::Object,
                    OBJECT_TYPE,
                    FieldMap::from([
                        ("sha256".to_owned(), s(sha)),
                        ("refs".to_owned(), Value::U64(delta.unsigned_abs())),
                        ("deleting".to_owned(), Value::Bool(false)),
                    ]),
                );
            }
            None => {
                return Err(StoredThemeError::corrupt(format!(
                    "blob {sha} has no reference row, but a row naming it is being removed"
                )));
            }
        }
    }
    Ok(Staged::Ready)
}

/// Write each blob of `bytes` (keyed by its SHA-256) that `wanted` names and the store does
/// not hold yet. Storing an existing blob is a no-op. Call only after the commit that
/// counted the references (module docs).
pub(super) async fn write_missing(
    blobs: &dyn BlobStore,
    wanted: &BTreeSet<&str>,
    bytes: &BTreeMap<String, Vec<u8>>,
) -> Result<()> {
    for (sha, body) in bytes {
        if !wanted.contains(sha.as_str()) {
            continue;
        }
        debug_assert_eq!(&sha256_hex(body), sha, "blob bytes keyed by their own hash");
        let key = blob_key(sha);
        if !blobs.exists(&key).await? {
            blobs.put(&key, body.clone()).await?;
        }
    }
    Ok(())
}

/// The bytes of `path` in a tree, checked against its entry. Missing bytes (a writer that
/// crashed between its commit and its byte write, section 11.8) are refused naming the file;
/// bytes that do not match their hash are a store fault.
pub(super) async fn read_entry(
    blobs: &dyn BlobStore,
    path: &str,
    entry: &TreeEntry,
) -> Result<Vec<u8>> {
    fetch_entry(blobs, path, entry).await?.ok_or_else(|| {
        StoredThemeError::invalid_path(
            path,
            format!(
                "the stored bytes of {path} (blob {}) are missing; write the file again",
                entry.sha256
            ),
        )
    })
}

/// The bytes of `path` in a tree, checked against its entry, or `None` when the blob store
/// does not hold them (yet: a writer stores the bytes only after its commit, section 11.8).
/// Bytes that do not match their hash are a store fault.
pub(super) async fn fetch_entry(
    blobs: &dyn BlobStore,
    path: &str,
    entry: &TreeEntry,
) -> Result<Option<Vec<u8>>> {
    let bytes = match blobs.get(&blob_key(&entry.sha256)).await {
        Ok(bytes) => bytes,
        Err(CoreError::NotFound { .. }) => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    if bytes.len() as u64 != entry.size || sha256_hex(&bytes) != entry.sha256 {
        return Err(StoredThemeError::corrupt(format!(
            "the stored bytes of {path} do not match blob {}",
            entry.sha256
        )));
    }
    Ok(Some(bytes))
}

/// Every file of `tree`, read from its blobs, as the loader's file map.
pub(super) async fn load_tree(blobs: &dyn BlobStore, tree: &Tree) -> Result<ThemeFiles> {
    let mut files = BTreeMap::new();
    for (path, entry) in tree.iter() {
        files.insert(path.to_owned(), read_entry(blobs, path, entry).await?);
    }
    ThemeFiles::new(files).map_err(StoredThemeError::corrupt)
}
