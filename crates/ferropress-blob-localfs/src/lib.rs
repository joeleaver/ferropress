//! # ferropress-blob-localfs
//!
//! The baseline [`BlobStore`] adapter: store bytes on the local filesystem under
//! a single root directory. Backs BOTH media originals and the prerendered HTML
//! output cache (the serve layer puts rendered pages here; the DB only ever holds
//! the [`BlobKey`], never the bytes).
//!
//! Key mapping: a [`BlobKey`] is a relative, slash-delimited path under `root`.
//! To stay portable and safe, the adapter rejects keys that would escape `root`
//! (absolute paths, `..` components) — see [`LocalFsBlobStore::resolve`].
//!
//! All I/O goes through `tokio::fs` (or the blocking pool) so the async
//! [`BlobStore`] methods never block the runtime. A future object-store adapter
//! (S3/GCS/jkbase blob) is a separate crate implementing the same port.
//!
//! Versioned cells (the port's compare-and-set cache writes) are files with a
//! small header in front of their bytes (see `cell`). Each cell's writes are
//! serialized across threads and processes by a striped file lock, and prefix
//! invalidation is a floor in a small metadata file, so no operation holds a
//! store-wide lock (see `versioned` and `floors`). Every write is durable
//! before it returns (see `fsio`). The top-level `.ferropress-blob/` directory
//! holds the locks and the floors, and is reserved: no key may start with it.
//!
//! # Same host only
//!
//! The root must be on a local filesystem, shared at most by processes on one host.
//! Several server processes on one machine may share a root: the striped and floors
//! locks are advisory file locks, which exclude other processes. Servers on different
//! hosts must not share one over a network filesystem (NFS, SMB, a FUSE mount):
//!
//!   * reads take no lock and look up the floors file by name, trusting that a rename
//!     is seen at once by every reader. An NFS client caches name lookups and file
//!     attributes for seconds, so a server could keep reading floors from before an
//!     invalidation and serve cells the invalidation hid;
//!   * the locks are `flock` locks, which NFS may emulate locally or not at all, so two
//!     hosts' compare-and-set writes to one cell would no longer exclude each other.
//!
//! The temp names are unique across hosts all the same (see `fsio`), so a misconfigured
//! shared root cannot tear a file, but nothing else here holds across hosts. A site
//! served from several hosts needs a blob adapter built for that (an object store),
//! not this one over a network mount.

use std::path::{Component, Path, PathBuf};

use async_trait::async_trait;

use ferropress_core::error::CoreError;
use ferropress_core::error::Result as CoreResult;
use ferropress_core::ports::{BlobKey, BlobStore, CellVersion, CellWrite, PrefixInvalidation};

mod cell;
mod floors;
mod fsio;
mod versioned;
#[cfg(test)]
mod versioned_tests;

/// Local-filesystem blob storage rooted at a single directory.
#[derive(Debug, Clone)]
pub struct LocalFsBlobStore {
    root: PathBuf,
}

impl LocalFsBlobStore {
    /// Create a store rooted at `root`. The directory is created on first write
    /// (per-key parent `create_dir_all`), so construction itself does no I/O.
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    /// The configured root directory.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Resolve a [`BlobKey`] to a path under `root`, rejecting any key that could
    /// escape the root via an absolute component, a `..` segment, a NUL byte, or
    /// a backslash (which some platforms treat as a separator). Returns
    /// `CoreError::Validation` for an unsafe or empty key.
    ///
    /// This is the path-traversal guard — it must run before every filesystem op.
    fn resolve(&self, key: &BlobKey) -> CoreResult<PathBuf> {
        self.resolve_normalized(key).map(|(path, _)| path)
    }

    /// [`resolve`](Self::resolve), also returning the key in normalized form (`.` segments
    /// and any trailing `/` dropped), which is how prefix floors are recorded and matched.
    fn resolve_normalized(&self, key: &BlobKey) -> CoreResult<(PathBuf, String)> {
        let raw = key.0.as_str();

        if raw.is_empty() {
            return Err(CoreError::Validation("blob key is empty".into()));
        }
        // NUL bytes can't appear in a path and may truncate it at the syscall
        // boundary; reject outright. Backslashes are rejected because they are a
        // path separator on some platforms and would let a key sidestep the
        // slash-delimited component checks below.
        if raw.contains('\0') {
            return Err(CoreError::Validation(format!(
                "blob key {raw:?} contains a NUL byte"
            )));
        }
        if raw.contains('\\') {
            return Err(CoreError::Validation(format!(
                "blob key {raw:?} contains a backslash"
            )));
        }

        // The key is a relative, slash-delimited path. Reject any leading slash
        // (absolute) before we even split, so "/etc/passwd" can't be read as a
        // sequence of harmless-looking components.
        if raw.starts_with('/') {
            return Err(CoreError::Validation(format!(
                "blob key {raw:?} must be relative (no leading '/')"
            )));
        }

        let mut path = self.root.clone();
        let mut normalized: Vec<&str> = Vec::new();

        // Walk the key as a `Path` and inspect each component. Only plain normal
        // segments are allowed; `.` is skipped as no-op noise, everything else
        // (`..`, a root/prefix component, …) is a traversal attempt and rejected.
        for component in Path::new(raw).components() {
            match component {
                Component::Normal(seg) => {
                    // The first segment must not name the adapter's own metadata directory.
                    if normalized.is_empty() && seg == floors::META_DIR {
                        return Err(CoreError::Validation(format!(
                            "blob key {raw:?} is in the reserved {:?} directory",
                            floors::META_DIR
                        )));
                    }
                    path.push(seg);
                    // `raw` is UTF-8, so each of its segments is too.
                    normalized.push(seg.to_str().unwrap_or_default());
                }
                Component::CurDir => {
                    // "." / "a/./b" — harmless noise, drop it.
                }
                Component::ParentDir => {
                    return Err(CoreError::Validation(format!(
                        "blob key {raw:?} contains a '..' component"
                    )));
                }
                Component::RootDir | Component::Prefix(_) => {
                    return Err(CoreError::Validation(format!(
                        "blob key {raw:?} must be relative (no root/prefix)"
                    )));
                }
            }
        }

        // A key made entirely of "." segments (e.g. "." or "./") resolves to the
        // root itself, which is not a blob path.
        if normalized.is_empty() {
            return Err(CoreError::Validation(format!(
                "blob key {raw:?} does not name a file under root"
            )));
        }

        Ok((path, normalized.join("/")))
    }

    /// Run a blocking filesystem operation on the blocking pool, as one task.
    async fn blocking<T: Send + 'static>(
        op: impl FnOnce() -> CoreResult<T> + Send + 'static,
    ) -> CoreResult<T> {
        tokio::task::spawn_blocking(op)
            .await
            .map_err(|e| CoreError::Store(format!("blob store task failed: {e}")))?
    }
}

#[async_trait]
impl BlobStore for LocalFsBlobStore {
    async fn put(&self, key: &BlobKey, bytes: Vec<u8>) -> CoreResult<()> {
        // Durable and atomic (see `fsio`): a concurrent `get` sees the old bytes or the
        // new ones, never a half-written file, and neither does a reader after a crash.
        // Overwrites by design. A plain blob is a cell at version zero, so a key under a
        // prefix a floor has invalidated reads as absent (see the port docs).
        let path = self.resolve(key)?;
        Self::blocking(move || versioned::put_plain(&path, bytes)).await
    }

    async fn get(&self, key: &BlobKey) -> CoreResult<Vec<u8>> {
        let (path, key) = self.resolve_normalized(key)?;
        let root = self.root.clone();
        // A missing, tombstoned or floor-hidden cell reads as absent. `id` is not
        // meaningful for a path-addressed key.
        Self::blocking(move || versioned::get(&root, &path, &key))
            .await?
            .ok_or_else(|| CoreError::NotFound {
                type_name: "blob".into(),
                id: 0,
            })
    }

    async fn delete(&self, key: &BlobKey) -> CoreResult<()> {
        let path = self.resolve(key)?;
        // Durable; deleting a missing key is a no-op per the port contract.
        Self::blocking(move || fsio::remove_if_present(&path)).await
    }

    async fn exists(&self, key: &BlobKey) -> CoreResult<bool> {
        let (path, key) = self.resolve_normalized(key)?;
        let root = self.root.clone();
        Self::blocking(move || versioned::exists(&root, &path, &key)).await
    }

    async fn delete_prefix(&self, prefix: &BlobKey) -> CoreResult<()> {
        // `resolve` drops a trailing `/` (Path::components does) and — crucially —
        // rejects a prefix that names the ROOT itself ("", ".", "./"), so a bulk
        // evict can never wipe the whole store by accident.
        let path = self.resolve(prefix)?;
        // Segment-aligned semantics fall out of the filesystem layout: the prefix
        // is either a directory (a key subtree) or a plain file (an exact key) —
        // `a/b` can never match `a/bc`.
        match tokio::fs::remove_dir_all(&path).await {
            Ok(()) => return Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            // Not a directory → fall through to the single-file case.
            Err(e) if e.kind() == std::io::ErrorKind::NotADirectory => {}
            Err(e) => return Err(CoreError::Store(e.to_string())),
        }
        match tokio::fs::remove_file(&path).await {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(CoreError::Store(e.to_string())),
        }
    }

    async fn list_prefix(&self, prefix: &BlobKey) -> CoreResult<Vec<BlobKey>> {
        // The prefix names a subtree or an exact blob (a leaf), which lists itself. The
        // whole walk runs as one blocking task.
        let (path, prefix) = self.resolve_normalized(prefix)?;
        let root = self.root.clone();
        let keys = Self::blocking(move || versioned::list(&root, &path, &prefix)).await?;
        Ok(keys.into_iter().map(BlobKey).collect())
    }

    async fn put_versioned(
        &self,
        key: &BlobKey,
        version: CellVersion,
        write: CellWrite,
    ) -> CoreResult<bool> {
        let (path, key) = self.resolve_normalized(key)?;
        let root = self.root.clone();
        Self::blocking(move || versioned::put(&root, &path, &key, version, write)).await
    }

    async fn invalidate_prefix(
        &self,
        prefix: &BlobKey,
        how: PrefixInvalidation,
    ) -> CoreResult<CellVersion> {
        let (path, prefix) = self.resolve_normalized(prefix)?;
        let root = self.root.clone();
        Self::blocking(move || versioned::invalidate_prefix(&root, &path, &prefix, how)).await
    }

    async fn compact_tombstones(&self, prefix: &BlobKey, below: CellVersion) -> CoreResult<()> {
        let (path, prefix) = self.resolve_normalized(prefix)?;
        let root = self.root.clone();
        Self::blocking(move || versioned::compact_tombstones(&root, &path, &prefix, below)).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn store() -> (TempDir, LocalFsBlobStore) {
        let dir = TempDir::new().expect("create temp dir");
        let store = LocalFsBlobStore::new(dir.path());
        (dir, store)
    }

    #[tokio::test]
    async fn put_get_delete_roundtrip() {
        let (_dir, store) = store();
        let key = BlobKey("media/2026/photo.bin".into());
        let bytes = b"hello ferropress".to_vec();

        // Absent before put.
        assert!(!store.exists(&key).await.unwrap());

        // put creates nested parent dirs and writes.
        store.put(&key, bytes.clone()).await.unwrap();
        assert!(store.exists(&key).await.unwrap());
        assert_eq!(store.get(&key).await.unwrap(), bytes);

        // put overwrites by design.
        let bytes2 = b"new contents".to_vec();
        store.put(&key, bytes2.clone()).await.unwrap();
        assert_eq!(store.get(&key).await.unwrap(), bytes2);

        // delete removes; afterwards it's gone.
        store.delete(&key).await.unwrap();
        assert!(!store.exists(&key).await.unwrap());
    }

    #[tokio::test]
    async fn delete_is_idempotent() {
        let (_dir, store) = store();
        let key = BlobKey("never/written.bin".into());
        // Deleting a missing key is Ok per the contract.
        store.delete(&key).await.unwrap();
        store.delete(&key).await.unwrap();
    }

    #[tokio::test]
    async fn get_missing_is_not_found() {
        let (_dir, store) = store();
        let key = BlobKey("missing.bin".into());
        match store.get(&key).await {
            Err(CoreError::NotFound { type_name, id }) => {
                assert_eq!(type_name, "blob");
                assert_eq!(id, 0);
            }
            other => panic!("expected NotFound, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn traversal_key_is_rejected() {
        let (_dir, store) = store();
        for raw in [
            "../escape",
            "a/../../escape",
            "/etc/passwd",
            "",
            ".",
            "./",
            "win\\path",
            "has\0nul",
        ] {
            let key = BlobKey(raw.into());
            let err = store
                .resolve(&key)
                .expect_err(&format!("key {raw:?} should be rejected"));
            assert!(
                matches!(err, CoreError::Validation(_)),
                "key {raw:?} should be a Validation error, got {err:?}"
            );
        }
    }

    #[tokio::test]
    async fn unsafe_key_blocks_io_ops() {
        let (_dir, store) = store();
        let key = BlobKey("../escape".into());
        // The guard runs before any FS op, so every method rejects the key
        // without touching the filesystem.
        assert!(store.put(&key, vec![1, 2, 3]).await.is_err());
        assert!(store.get(&key).await.is_err());
        assert!(store.delete(&key).await.is_err());
        assert!(store.exists(&key).await.is_err());
    }

    #[tokio::test]
    async fn delete_prefix_evicts_the_subtree_and_nothing_else() {
        let (_dir, store) = store();
        for k in [
            "prerender/listing/term/category/news.html",
            "prerender/listing/term/category/news/page/2.html",
            "prerender/listing/term/tag/rust.html",
            "prerender/listing/index.html",
            "prerender/page/about.html",
        ] {
            store.put(&BlobKey(k.into()), b"x".to_vec()).await.unwrap();
        }

        // Trailing slash tolerated; the whole subtree goes, siblings stay.
        store
            .delete_prefix(&BlobKey("prerender/listing/term/".into()))
            .await
            .unwrap();
        for gone in [
            "prerender/listing/term/category/news.html",
            "prerender/listing/term/category/news/page/2.html",
            "prerender/listing/term/tag/rust.html",
        ] {
            assert!(
                !store.exists(&BlobKey(gone.into())).await.unwrap(),
                "{gone}"
            );
        }
        for kept in ["prerender/listing/index.html", "prerender/page/about.html"] {
            assert!(store.exists(&BlobKey(kept.into())).await.unwrap(), "{kept}");
        }

        // Idempotent on an already-empty prefix; also works on an EXACT leaf key.
        store
            .delete_prefix(&BlobKey("prerender/listing/term".into()))
            .await
            .unwrap();
        store
            .delete_prefix(&BlobKey("prerender/listing/index.html".into()))
            .await
            .unwrap();
        assert!(
            !store
                .exists(&BlobKey("prerender/listing/index.html".into()))
                .await
                .unwrap()
        );
    }

    #[tokio::test]
    async fn delete_prefix_never_names_the_root() {
        let (_dir, store) = store();
        store
            .put(&BlobKey("keep.bin".into()), b"x".to_vec())
            .await
            .unwrap();
        // The root-wipe shapes are Validation errors, not a store nuke.
        for raw in ["", ".", "./", "/"] {
            assert!(
                store.delete_prefix(&BlobKey(raw.into())).await.is_err(),
                "prefix {raw:?} must be rejected"
            );
        }
        assert!(store.exists(&BlobKey("keep.bin".into())).await.unwrap());
    }

    #[tokio::test]
    async fn list_prefix_walks_sorted_and_skips_tmp_files() {
        let (_dir, store) = store();
        for k in [
            "t/b/two.html",
            "t/a/one.html",
            "t/zero.html",
            "other/x.html",
        ] {
            store.put(&BlobKey(k.into()), b"x".to_vec()).await.unwrap();
        }
        // A lingering in-flight temp file (crashed put) must not be listed.
        tokio::fs::write(store.root().join("t/.orphan.html.1.2.tmp"), b"x")
            .await
            .unwrap();

        let keys = store.list_prefix(&BlobKey("t/".into())).await.unwrap();
        assert_eq!(
            keys.iter().map(|k| k.0.as_str()).collect::<Vec<_>>(),
            vec!["t/a/one.html", "t/b/two.html", "t/zero.html"],
        );

        // A leaf key lists itself; an empty prefix subtree lists nothing.
        assert_eq!(
            store
                .list_prefix(&BlobKey("t/zero.html".into()))
                .await
                .unwrap(),
            vec![BlobKey("t/zero.html".into())]
        );
        assert!(
            store
                .list_prefix(&BlobKey("nowhere/".into()))
                .await
                .unwrap()
                .is_empty()
        );
    }

    #[tokio::test]
    async fn dot_segments_are_normalized() {
        let (_dir, store) = store();
        // Interior "." segments are harmless noise and should resolve fine.
        let key = BlobKey("a/./b/c.bin".into());
        store.put(&key, b"ok".to_vec()).await.unwrap();
        assert_eq!(store.get(&key).await.unwrap(), b"ok".to_vec());
        // The resolved path stays under root.
        let resolved = store.resolve(&key).unwrap();
        assert!(resolved.starts_with(store.root()));
        assert!(resolved.ends_with("a/b/c.bin"));
    }
}
