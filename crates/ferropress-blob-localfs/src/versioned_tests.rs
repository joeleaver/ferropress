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
/// A compaction bound above every version the tests write: compact every tombstone.
const ALL: CellVersion = CellVersion(u128::MAX);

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
async fn older_than_hides_older_cells_and_floors_the_subtree() {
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
    assert_eq!(read(&store, "t/a.html").await, None, "older cell hidden");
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
    store.compact_tombstones(&key("t"), ALL).await.unwrap();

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
async fn everything_hides_every_cell_and_floors_above_all_of_them() {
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

    store.compact_tombstones(&key("p"), ALL).await.unwrap();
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

/// Compaction leaves the tombstones at or above its bound, and raises the floor only to the
/// highest one it removed: a writer at the bound is refused only where a tombstone stands.
#[tokio::test]
async fn compaction_keeps_tombstones_at_or_above_its_bound_and_floors_below_it() {
    let (_dir, store) = store();
    for (k, v) in [("p/old.html", 5), ("p/new.html", 12)] {
        store
            .put_versioned(&key(k), CellVersion(v), CellWrite::Tombstone)
            .await
            .unwrap();
    }

    store
        .compact_tombstones(&key("p"), CellVersion(10))
        .await
        .unwrap();

    let left: Vec<_> = std::fs::read_dir(_dir.path().join("p"))
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    assert_eq!(
        left,
        ["new.html"],
        "only the tombstone below the bound goes"
    );
    assert!(
        !store
            .put_versioned(&key("p/old.html"), CellVersion(4), bytes("stale"))
            .await
            .unwrap(),
        "the removed tombstone still refuses what it refused"
    );
    assert!(
        store
            .put_versioned(&key("p/other.html"), CellVersion(10), bytes("fresh"))
            .await
            .unwrap(),
        "a writer at the bound is not refused by the floor"
    );
    assert!(
        !store
            .put_versioned(&key("p/new.html"), CellVersion(11), bytes("stale"))
            .await
            .unwrap(),
        "the tombstone kept still refuses older writes"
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

#[tokio::test]
async fn hidden_cells_are_absent_to_every_read_until_compaction_removes_them() {
    let (dir, store) = store();
    for (k, v) in [("h/a.html", V1), ("h/x/b.html", V1), ("h/c.html", V3)] {
        store.put_versioned(&key(k), v, bytes(k)).await.unwrap();
    }
    store
        .invalidate_prefix(&key("h"), PrefixInvalidation::OlderThan(V2))
        .await
        .unwrap();

    // The invalidation wrote one floor and touched no cell...
    assert!(dir.path().join("h/a.html").exists());
    // ...yet no read sees the cells below it.
    assert!(!store.exists(&key("h/a.html")).await.unwrap());
    assert_eq!(read(&store, "h/x/b.html").await, None);
    assert_eq!(
        store.list_prefix(&key("h")).await.unwrap(),
        vec![key("h/c.html")]
    );
    assert_eq!(
        store.list_prefix(&key("h/a.html")).await.unwrap(),
        Vec::<BlobKey>::new(),
        "a hidden leaf lists nothing"
    );

    // Compaction removes the hidden files and keeps the visible one.
    store.compact_tombstones(&key("h"), ALL).await.unwrap();
    assert!(!dir.path().join("h/a.html").exists());
    assert!(!dir.path().join("h/x/b.html").exists());
    assert_eq!(read(&store, "h/c.html").await.as_deref(), Some("h/c.html"));
    // The floor outlives the cells it hid.
    assert!(
        !store
            .put_versioned(&key("h/a.html"), V1, bytes("stale"))
            .await
            .unwrap()
    );
}

/// A plain blob is a cell at version zero, so a plain `put` under an invalidated prefix
/// is hidden like any cell below the floor.
#[tokio::test]
async fn a_plain_put_under_a_floor_reads_as_absent() {
    let (_dir, store) = store();
    store
        .invalidate_prefix(&key("f"), PrefixInvalidation::OlderThan(V1))
        .await
        .unwrap();
    store.put(&key("f/plain.bin"), b"p".to_vec()).await.unwrap();
    assert_eq!(read(&store, "f/plain.bin").await, None);
    store.put(&key("g/plain.bin"), b"p".to_vec()).await.unwrap();
    assert_eq!(read(&store, "g/plain.bin").await.as_deref(), Some("p"));
}

/// A fill never waits behind an invalidation: while another holder (a thread standing in
/// for a floor update in any process) has the floors lock, versioned writes and reads
/// still complete.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn fills_and_reads_never_wait_on_the_floors_lock() {
    let dir = TempDir::new().unwrap();
    let floors_lock = dir.path().join(crate::floors::META_DIR).join("floors.lock");
    let (held_tx, held_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
    let holder = std::thread::spawn(move || {
        crate::fsio::locked(&floors_lock, || {
            held_tx.send(()).unwrap();
            release_rx.recv().unwrap();
            Ok(())
        })
        .unwrap();
    });
    held_rx.recv().unwrap();

    let store = LocalFsBlobStore::new(dir.path());
    let fill = async {
        assert!(
            store
                .put_versioned(&key("w/page.html"), V2, bytes("filled"))
                .await
                .unwrap()
        );
        read(&store, "w/page.html").await
    };
    let filled = tokio::time::timeout(std::time::Duration::from_secs(10), fill)
        .await
        .expect("a fill completes while the floors lock is held");
    assert_eq!(filled.as_deref(), Some("filled"));

    release_tx.send(()).unwrap();
    holder.join().unwrap();
}

/// Writers and invalidations from separate store values (standing in for separate
/// processes) race over one subtree. Each round, every writer writes the same key at once,
/// each at its own version, while an invalidator raises the subtree's floor. Whatever the
/// interleaving, a key holds exactly its newest write if that write is at or above the
/// final floor, and nothing otherwise: an older write never replaces a newer one (the
/// compare-and-set under the stripe lock), and no cell below the floor stays visible.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn racing_fills_and_invalidations_keep_each_keys_newest_write_or_nothing() {
    const WRITERS: u128 = 4;
    const ROUNDS: u128 = 60;
    // The invalidator trails the writers by a round and a half, so it lands among a
    // round's writes, hiding the round before and part of the current one.
    const LAG: u128 = WRITERS + WRITERS / 2;
    let dir = TempDir::new().unwrap();
    let start = Arc::new(tokio::sync::Barrier::new(WRITERS as usize + 1));
    let mut tasks = Vec::new();
    for writer in 0..WRITERS {
        let store = LocalFsBlobStore::new(dir.path());
        let start = Arc::clone(&start);
        tasks.push(tokio::spawn(async move {
            for round in 0..ROUNDS {
                start.wait().await;
                let version = CellVersion(round * WRITERS + writer + 1);
                store
                    .put_versioned(
                        &key(&format!("r/p{round}.html")),
                        version,
                        bytes(&version.0.to_string()),
                    )
                    .await
                    .unwrap();
            }
        }));
    }
    let invalidator = LocalFsBlobStore::new(dir.path());
    tasks.push(tokio::spawn(async move {
        for round in 0..ROUNDS {
            start.wait().await;
            let floor = CellVersion((round * WRITERS).saturating_sub(LAG));
            invalidator
                .invalidate_prefix(&key("r"), PrefixInvalidation::OlderThan(floor))
                .await
                .unwrap();
        }
    }));
    for task in tasks {
        task.await.unwrap();
    }

    let store = LocalFsBlobStore::new(dir.path());
    let floor = store
        .invalidate_prefix(&key("r"), PrefixInvalidation::OlderThan(CellVersion::ZERO))
        .await
        .unwrap();
    assert_eq!(
        floor,
        CellVersion((ROUNDS - 1) * WRITERS - LAG),
        "floors only rise"
    );
    let mut kept = 0;
    for round in 0..ROUNDS {
        let newest = CellVersion(round * WRITERS + WRITERS);
        let expected = (newest >= floor).then(|| newest.0.to_string());
        kept += usize::from(expected.is_some());
        assert_eq!(
            read(&store, &format!("r/p{round}.html")).await,
            expected,
            "round {round}: the newest write, or nothing below the floor {floor:?}"
        );
    }
    assert!(kept > 0, "some rounds land above the final floor");
}

/// Compaction raises the refuse floor BEFORE it removes a tombstone, so a stale write
/// arriving right after the removal (no tombstone left, no lock held) is still refused.
/// Deterministic: the write runs at the exact moment the compaction reports a removal.
#[tokio::test]
async fn a_stale_write_racing_compaction_is_refused_once_the_tombstone_is_gone() {
    let (dir, store) = store();
    let gone = key("p/gone.html");
    store
        .put_versioned(&gone, CellVersion(9), CellWrite::Tombstone)
        .await
        .unwrap();
    let (gone_path, gone_key) = store.resolve_normalized(&gone).unwrap();
    let (prefix_path, prefix) = store.resolve_normalized(&key("p")).unwrap();

    let mut raced = Vec::new();
    crate::versioned::compact_observed(dir.path(), &prefix_path, &prefix, ALL, &mut |removed| {
        assert_eq!(removed, gone_key);
        assert!(!gone_path.exists(), "reported once the tombstone is gone");
        let accepted = crate::versioned::put(
            dir.path(),
            &gone_path,
            &gone_key,
            CellVersion(8),
            bytes("stale"),
        )
        .unwrap();
        raced.push(accepted);
    })
    .unwrap();

    assert_eq!(raced, [false], "the stale write is refused by the floor");
    assert_eq!(read(&store, "p/gone.html").await, None);
}

/// A bounded invalidation floors at `older_than` while nothing around the prefix is above
/// the ceiling, and above everything once something is.
#[tokio::test]
async fn a_bounded_invalidation_floors_above_everything_once_a_version_passes_the_ceiling() {
    let (_dir, store) = store();
    store
        .put_versioned(&key("b/old.html"), CellVersion(5), bytes("old"))
        .await
        .unwrap();
    store
        .put_versioned(&key("b/kept.html"), CellVersion(20), bytes("kept"))
        .await
        .unwrap();
    let bounded = |older_than, ceiling| PrefixInvalidation::OlderThanBounded {
        older_than: CellVersion(older_than),
        ceiling: CellVersion(ceiling),
    };

    let floor = store
        .invalidate_prefix(&key("b"), bounded(10, 30))
        .await
        .unwrap();
    assert_eq!(floor, CellVersion(10), "nothing is above the ceiling");
    assert_eq!(read(&store, "b/old.html").await, None);
    assert_eq!(read(&store, "b/kept.html").await.as_deref(), Some("kept"));

    let floor = store
        .invalidate_prefix(&key("b"), bounded(12, 15))
        .await
        .unwrap();
    assert_eq!(
        floor,
        CellVersion(21),
        "a cell above the ceiling: floor above it"
    );
    assert_eq!(read(&store, "b/kept.html").await, None);

    store
        .invalidate_prefix(
            &key("other"),
            PrefixInvalidation::OlderThan(CellVersion(40)),
        )
        .await
        .unwrap();
    let floor = store
        .invalidate_prefix(&key("b"), bounded(22, 30))
        .await
        .unwrap();
    assert_eq!(
        floor,
        CellVersion(22),
        "a floor on an unrelated prefix does not count"
    );

    let floor = store
        .invalidate_prefix(&key("b/sub"), bounded(23, 22))
        .await
        .unwrap();
    assert_eq!(
        floor,
        CellVersion(23),
        "a covering floor at the ceiling is within it"
    );
    let floor = store
        .invalidate_prefix(&key("b"), bounded(20, 22))
        .await
        .unwrap();
    assert_eq!(
        floor,
        CellVersion(24),
        "the floor inside (23) is above the ceiling"
    );
}
