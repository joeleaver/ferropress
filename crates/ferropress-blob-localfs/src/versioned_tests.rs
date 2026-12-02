//! The versioned-cell contract of the port, against the local filesystem.

use std::sync::Arc;

use ferropress_core::error::CoreError;
use ferropress_core::ports::{BlobKey, BlobStore, CellVersion, CellWrite, PrefixInvalidation};
use tempfile::TempDir;

use crate::LocalFsBlobStore;

fn store() -> (TempDir, LocalFsBlobStore) {
    let dir = TempDir::new().expect("create temp dir");
    let store = LocalFsBlobStore::new(dir.path());
    (dir, store)
}

fn key(k: &str) -> BlobKey {
    BlobKey(k.to_owned())
}

fn bytes(b: &str) -> CellWrite {
    CellWrite::Bytes(b.as_bytes().to_vec())
}

const V1: CellVersion = CellVersion(1);
const V2: CellVersion = CellVersion(2);
const V3: CellVersion = CellVersion(3);

async fn read(store: &LocalFsBlobStore, k: &str) -> Option<String> {
    match store.get(&key(k)).await {
        Ok(b) => Some(String::from_utf8(b).unwrap()),
        Err(CoreError::NotFound { .. }) => None,
        Err(e) => panic!("get {k}: {e}"),
    }
}

#[tokio::test]
async fn a_write_never_replaces_a_newer_cell() {
    let (_dir, store) = store();
    let k = key("cache/a.html");
    assert!(store.put_versioned(&k, V2, bytes("two")).await.unwrap());
    assert!(!store.put_versioned(&k, V1, bytes("one")).await.unwrap());
    assert_eq!(read(&store, "cache/a.html").await.as_deref(), Some("two"));
    assert!(
        store
            .put_versioned(&k, V2, bytes("two again"))
            .await
            .unwrap(),
        "an equal version replaces",
    );
    assert!(store.put_versioned(&k, V3, bytes("three")).await.unwrap());
    assert_eq!(read(&store, "cache/a.html").await.as_deref(), Some("three"));
}

#[tokio::test]
async fn a_tombstone_reads_as_absent_and_refuses_older_writes() {
    let (_dir, store) = store();
    let k = key("cache/a.html");
    store.put_versioned(&k, V1, bytes("one")).await.unwrap();
    assert!(
        store
            .put_versioned(&k, V2, CellWrite::Tombstone)
            .await
            .unwrap()
    );

    assert_eq!(read(&store, "cache/a.html").await, None);
    assert!(!store.exists(&k).await.unwrap());
    assert!(store.list_prefix(&key("cache")).await.unwrap().is_empty());
    assert!(store.list_prefix(&k).await.unwrap().is_empty());

    assert!(!store.put_versioned(&k, V1, bytes("stale")).await.unwrap());
    assert_eq!(read(&store, "cache/a.html").await, None);
    assert!(store.put_versioned(&k, V2, bytes("fresh")).await.unwrap());
    assert_eq!(read(&store, "cache/a.html").await.as_deref(), Some("fresh"));
}

#[tokio::test]
async fn a_plain_blob_is_a_cell_at_version_zero() {
    let (_dir, store) = store();
    let k = key("cache/a.html");
    store.put(&k, b"legacy".to_vec()).await.unwrap();
    assert!(
        store
            .put_versioned(&k, CellVersion::ZERO, bytes("v0"))
            .await
            .unwrap()
    );
    assert!(store.put_versioned(&k, V1, bytes("v1")).await.unwrap());
    // A plain put stays unconditional.
    store.put(&k, b"plain".to_vec()).await.unwrap();
    assert_eq!(read(&store, "cache/a.html").await.as_deref(), Some("plain"));
}

#[tokio::test]
async fn older_than_removes_older_cells_and_floors_the_subtree() {
    let (_dir, store) = store();
    store
        .put_versioned(&key("t/a.html"), V1, bytes("a"))
        .await
        .unwrap();
    store
        .put_versioned(&key("t/x/b.html"), V3, bytes("b"))
        .await
        .unwrap();
    store
        .put_versioned(&key("tx/c.html"), V1, bytes("c"))
        .await
        .unwrap();

    let floor = store
        .invalidate_prefix(&key("t/"), PrefixInvalidation::OlderThan(V2))
        .await
        .unwrap();
    assert_eq!(floor, V2);
    assert_eq!(read(&store, "t/a.html").await, None, "older cell removed");
    assert_eq!(
        read(&store, "t/x/b.html").await.as_deref(),
        Some("b"),
        "newer kept"
    );
    assert_eq!(
        read(&store, "tx/c.html").await.as_deref(),
        Some("c"),
        "segment-aligned"
    );

    // The floor covers keys nobody had written yet.
    assert!(
        !store
            .put_versioned(&key("t/new.html"), V1, bytes("n"))
            .await
            .unwrap()
    );
    assert!(
        store
            .put_versioned(&key("t/new.html"), V2, bytes("n"))
            .await
            .unwrap()
    );
    assert!(
        store
            .put_versioned(&key("tx/d.html"), V1, bytes("d"))
            .await
            .unwrap()
    );
}

#[tokio::test]
async fn a_write_refused_by_a_floor_removes_the_cell_it_could_not_replace() {
    let (_dir, store) = store();
    // Compaction raises a floor over live cells it does not remove: the way a cell comes
    // to sit below the floor covering it.
    store
        .put_versioned(&key("t/old.html"), V2, bytes("two"))
        .await
        .unwrap();
    store
        .put_versioned(&key("t/new.html"), CellVersion(10), bytes("ten"))
        .await
        .unwrap();
    store
        .put_versioned(&key("t/gone.html"), CellVersion(9), CellWrite::Tombstone)
        .await
        .unwrap();
    store.compact_tombstones(&key("t")).await.unwrap();

    assert!(
        !store
            .put_versioned(&key("t/old.html"), V3, bytes("three"))
            .await
            .unwrap()
    );
    assert_eq!(
        read(&store, "t/old.html").await,
        None,
        "the stale cell is removed"
    );
    assert!(
        !store
            .put_versioned(&key("t/new.html"), V3, bytes("three"))
            .await
            .unwrap()
    );
    assert_eq!(
        read(&store, "t/new.html").await.as_deref(),
        Some("ten"),
        "a newer cell is never removed by a refused write",
    );
}

#[tokio::test]
async fn everything_removes_every_cell_and_floors_above_all_of_them() {
    let (_dir, store) = store();
    store
        .put_versioned(&key("c/a.html"), CellVersion(40), bytes("a"))
        .await
        .unwrap();
    store
        .put_versioned(&key("c/b.html"), V1, CellWrite::Tombstone)
        .await
        .unwrap();
    store
        .invalidate_prefix(
            &key("c/sub"),
            PrefixInvalidation::OlderThan(CellVersion(55)),
        )
        .await
        .unwrap();

    let floor = store
        .invalidate_prefix(&key("c"), PrefixInvalidation::Everything { newer_than: V2 })
        .await
        .unwrap();
    assert_eq!(
        floor,
        CellVersion(56),
        "above the cells and the floor inside"
    );
    assert_eq!(read(&store, "c/a.html").await, None);
    assert!(
        !store
            .put_versioned(&key("c/a.html"), CellVersion(55), bytes("x"))
            .await
            .unwrap()
    );
    assert!(
        store
            .put_versioned(&key("c/a.html"), floor, bytes("x"))
            .await
            .unwrap()
    );

    let again = store
        .invalidate_prefix(&key("c"), PrefixInvalidation::Everything { newer_than: V2 })
        .await
        .unwrap();
    assert!(again > floor, "each call floors above the last");
    let above = store
        .invalidate_prefix(
            &key("c"),
            PrefixInvalidation::Everything {
                newer_than: CellVersion(1_000),
            },
        )
        .await
        .unwrap();
    assert_eq!(above, CellVersion(1_001), "above `newer_than` too");
}

#[tokio::test]
async fn compaction_removes_tombstones_and_never_admits_what_they_refused() {
    let (_dir, store) = store();
    store
        .put_versioned(&key("p/gone.html"), CellVersion(9), CellWrite::Tombstone)
        .await
        .unwrap();
    store
        .put_versioned(&key("p/live.html"), V2, bytes("live"))
        .await
        .unwrap();

    store.compact_tombstones(&key("p")).await.unwrap();
    let files = std::fs::read_dir(_dir.path().join("p")).unwrap().count();
    assert_eq!(files, 1, "only the live cell's file remains");
    assert_eq!(
        read(&store, "p/live.html").await.as_deref(),
        Some("live"),
        "live cells stay"
    );

    assert!(
        !store
            .put_versioned(&key("p/gone.html"), CellVersion(8), bytes("stale"))
            .await
            .unwrap(),
        "still refused without its tombstone",
    );
    assert!(
        store
            .put_versioned(&key("p/gone.html"), CellVersion(9), bytes("x"))
            .await
            .unwrap()
    );
}

#[tokio::test]
async fn the_metadata_directory_is_not_a_key() {
    let (_dir, store) = store();
    for k in [
        ".ferropress-blob/floors",
        "./.ferropress-blob/lock",
        ".ferropress-blob",
    ] {
        assert!(matches!(
            store.put(&key(k), b"x".to_vec()).await,
            Err(CoreError::Validation(_))
        ));
    }
    // Only the top-level name is reserved.
    store
        .put(&key("a/.ferropress-blob"), b"x".to_vec())
        .await
        .unwrap();
}

/// Separate store values over one root stand in for separate servers: each opens its own
/// lock file handle, so their versioned writes exclude each other like separate processes'.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_writers_over_one_root_leave_the_newest_cell() {
    let dir = TempDir::new().unwrap();
    let k = key("shared/page.html");
    let mut writers = Vec::new();
    for version in (1..=64u128).rev() {
        let store = Arc::new(LocalFsBlobStore::new(dir.path()));
        let k = k.clone();
        writers.push(tokio::spawn(async move {
            store
                .put_versioned(&k, CellVersion(version), bytes(&version.to_string()))
                .await
                .unwrap()
        }));
    }
    for writer in writers {
        writer.await.unwrap();
    }
    let store = LocalFsBlobStore::new(dir.path());
    assert_eq!(
        read(&store, "shared/page.html").await.as_deref(),
        Some("64")
    );
}
