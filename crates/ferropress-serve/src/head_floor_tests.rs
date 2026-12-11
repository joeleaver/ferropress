//! A rebuild floors the cache at the store's head commit: it hides what could predate the
//! head and keeps what already reflects it, unless the store went back.

use super::*;
use crate::cache::commit_version;

/// The tag a render starting now carries (a live loop always tags its renders).
fn live_tag(engine: &ServeEngine) -> CellVersion {
    engine
        .prerender_cache()
        .begin_render()
        .tag()
        .expect("a live cache clock tags its renders")
}

/// The version just below commit `commit`'s first: the newest a render that predates the
/// commit can carry.
fn just_before(commit: u64) -> CellVersion {
    CellVersion(commit_version(commit).0 - 1)
}

async fn seed_cell(blobs: &Arc<dyn BlobStore>, path: &str, version: CellVersion) {
    let written = blobs
        .put_versioned(
            &cache_key(path),
            version,
            CellWrite::Bytes(path.as_bytes().to_vec()),
        )
        .await
        .expect("seed a cached page");
    assert!(written, "seeded {path}");
}

async fn cached(blobs: &Arc<dyn BlobStore>, path: &str) -> bool {
    blobs.exists(&cache_key(path)).await.expect("exists")
}

/// A store with a couple of commits, and its head.
async fn store_with_history() -> (Arc<dyn RhypeStore>, u64) {
    let store: Arc<dyn RhypeStore> = GapStore::open();
    seed_post(&store, "first").await;
    seed_post(&store, "second").await;
    let head = store.head_version().await.expect("head");
    assert!(head > 0, "the seeds committed");
    (store, head)
}

/// Startup hides every page that could predate the head and keeps a peer's page that
/// already reflects it; a peer that has applied the head keeps filling the cache.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn startup_keeps_the_pages_that_reflect_the_head_and_hides_the_rest() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (store, head) = store_with_history().await;
    let blobs: Arc<dyn BlobStore> = Arc::new(LocalFsBlobStore::new(dir.path()));
    seed_cell(&blobs, "/older", just_before(head)).await;
    seed_cell(&blobs, "/peer", commit_version(head)).await;

    let engine = engine_over(&store, &blobs);
    let _feed = engine.start_regen().await.expect("start regen");

    assert!(!cached(&blobs, "/older").await, "may predate the head");
    assert!(
        cached(&blobs, "/peer").await,
        "reflects every commit up to the head"
    );
    assert_eq!(
        live_tag(&engine),
        commit_version(head),
        "the clock is at the head"
    );
    let peer_fill = blobs
        .put_versioned(
            &cache_key("/fresh"),
            commit_version(head),
            CellWrite::Bytes(b"fresh".to_vec()),
        )
        .await
        .expect("fill");
    assert!(peer_fill, "a peer that applied the head is not refused");
    let lagging_fill = blobs
        .put_versioned(
            &cache_key("/lagging"),
            just_before(head),
            CellWrite::Bytes(b"lagging".to_vec()),
        )
        .await
        .expect("fill");
    assert!(
        !lagging_fill,
        "a render that may predate the head is refused"
    );
}

/// A cache holding a version above the store's head belongs to a history the store no
/// longer has (restored from an older backup): the whole cache is hidden.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn startup_over_a_store_that_went_back_hides_the_whole_cache() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (store, head) = store_with_history().await;
    let blobs: Arc<dyn BlobStore> = Arc::new(LocalFsBlobStore::new(dir.path()));
    seed_cell(&blobs, "/at-head", commit_version(head)).await;
    seed_cell(&blobs, "/gone-history", commit_version(head + 5)).await;

    let engine = engine_over(&store, &blobs);
    let _feed = engine.start_regen().await.expect("start regen");

    assert!(!cached(&blobs, "/gone-history").await);
    assert!(
        !cached(&blobs, "/at-head").await,
        "its version may name a commit of the gone history"
    );
    assert!(live_tag(&engine) > commit_version(head + 5));
}

/// A gap rebuild by an instance whose own clock is above the head (the store went back
/// under it) hides the whole cache too, even with no cell above the head.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_rebuild_whose_clock_passed_the_head_hides_the_whole_cache() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (store, head) = store_with_history().await;
    let blobs: Arc<dyn BlobStore> = Arc::new(LocalFsBlobStore::new(dir.path()));
    let engine = engine_over(&store, &blobs);
    let _feed = engine.start_regen().await.expect("start regen");
    seed_cell(&blobs, "/at-head", commit_version(head)).await;
    engine
        .prerender_cache()
        .advance_to(commit_version(head + 5));

    engine.resync_all("test: the store went back").await;

    assert!(!cached(&blobs, "/at-head").await);
    assert!(live_tag(&engine) > commit_version(head + 5));
}
