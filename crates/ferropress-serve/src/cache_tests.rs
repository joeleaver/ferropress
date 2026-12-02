//! The prerender cache's versioning: the clock, the dead-loop poison, `evict_now`, the
//! whole-cache supersede a rebuild does, and tombstone compaction (directly and from the
//! regen loop every [`COMPACT_EVERY`] changes).

use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};

use async_trait::async_trait;
use ferropress_blob_localfs::LocalFsBlobStore;
use ferropress_core::error::CoreError;
use ferropress_core::query::{Change, ChangeKind, FeedEvent};
use ferropress_core::store::RhypeStore;
use ferropress_core::value::{ObjectId, TypeName};
use ferropress_core::{COMMENT_TYPE, POST_TYPE};
use ferropress_render::NoCustomBlocks;
use ferropress_store_embedded::EmbeddedStore;
use tokio_stream::wrappers::UnboundedReceiverStream;

use super::*;
use crate::{RegenFeed, ServeEngine, cache_key};

fn cache_in(dir: &Path) -> PrerenderCache {
    PrerenderCache::new(Arc::new(LocalFsBlobStore::new(dir)))
}

fn page_key(name: &str) -> BlobKey {
    BlobKey(format!("{CACHE_PREFIX}/{name}.json"))
}

#[test]
fn a_commit_outranks_every_epoch_of_the_commit_before_it() {
    assert!(commit_version(8) > CellVersion(commit_version(7).0 | u128::from(u64::MAX)));
    assert_eq!(commit_version(0), CellVersion::ZERO);
}

#[test]
fn the_clock_never_goes_back() {
    let dir = tempfile::tempdir().unwrap();
    let cache = cache_in(dir.path());
    cache.advance_to(commit_version(5));
    cache.advance_to(commit_version(3));
    assert_eq!(cache.begin_render().tag(), Some(commit_version(5)));
    let clone = cache.clone();
    clone.advance_to(commit_version(9));
    assert_eq!(
        cache.begin_render().tag(),
        Some(commit_version(9)),
        "clones share the clock"
    );
}

#[tokio::test]
async fn a_dead_regen_loop_stops_every_fill() {
    let dir = tempfile::tempdir().unwrap();
    let cache = cache_in(dir.path());
    let key = page_key("page");
    let running = cache.regen_running();
    let before = cache.begin_render();
    assert!(before.tag().is_some(), "a live loop's renders are tagged");
    drop(running);
    assert_eq!(
        cache.clone().begin_render().tag(),
        None,
        "clones see the poison"
    );
    assert!(
        !before.fill(&key, b"in flight".to_vec()).await.unwrap(),
        "a render already in flight when the loop died is not written either"
    );
    let after = cache.begin_render();
    assert!(!after.fill(&key, b"stale".to_vec()).await.unwrap());
    cache.advance_to(commit_version(3));
    assert_eq!(cache.begin_render().tag(), None, "poison is never cleared");
}

/// `evict_now` (the admin evicting a moved page's old path) tombstones at the clock: it
/// removes a fill no newer than the clock and refuses older renders afterwards, but never
/// removes the regen loop's write for a LATER commit.
#[tokio::test]
async fn evict_now_never_removes_a_newer_write() {
    let dir = tempfile::tempdir().unwrap();
    let cache = cache_in(dir.path());
    let _running = cache.regen_running();
    let (newer, older) = (page_key("newer"), page_key("older"));

    cache.advance_to(commit_version(2));
    let early = cache.begin_render();
    cache.advance_to(commit_version(3));
    assert!(
        cache
            .begin_render()
            .fill(&older, b"render at 3".to_vec())
            .await
            .unwrap()
    );
    cache
        .write(&newer, 5, b"regen of commit 5".to_vec())
        .await
        .unwrap();

    cache.evict_now(&newer).await.unwrap();
    cache.evict_now(&older).await.unwrap();

    assert_eq!(
        cache.blobs().get(&newer).await.unwrap(),
        b"regen of commit 5",
        "a write newer than the clock survives"
    );
    assert!(
        cache.blobs().get(&older).await.is_err(),
        "the render at the clock is evicted"
    );
    assert!(
        !early.fill(&older, b"render at 2".to_vec()).await.unwrap(),
        "a render older than the eviction cannot put the stale page back"
    );
}

/// A rebuild's `supersede_all` hides every cached entry, refuses every render taken
/// before it (even one tagged with a later commit), and returns a floor the clock must
/// reach before renders fill again.
#[tokio::test]
async fn supersede_all_drops_the_cache_and_refuses_earlier_renders() {
    let dir = tempfile::tempdir().unwrap();
    let cache = cache_in(dir.path());
    let _running = cache.regen_running();
    let (a, b) = (page_key("a"), page_key("b"));
    cache.write(&a, 5, b"regen of 5".to_vec()).await.unwrap();
    cache.advance_to(commit_version(5));
    let before = cache.begin_render();

    let floor = cache.supersede_all().await.unwrap();
    assert!(floor > commit_version(5), "the floor is above the clock");
    assert!(
        cache.blobs().get(&a).await.is_err(),
        "every entry is hidden"
    );
    assert!(
        !before.fill(&b, b"pre-rebuild".to_vec()).await.unwrap(),
        "a render from before the rebuild is refused"
    );

    cache.advance_to(floor);
    assert!(
        cache
            .begin_render()
            .fill(&b, b"post-rebuild".to_vec())
            .await
            .unwrap(),
        "renders fill again once the clock reaches the floor"
    );
    assert_eq!(cache.blobs().get(&b).await.unwrap(), b"post-rebuild");
}

/// `compact` removes the cache's tombstone files yet keeps refusing what they refused, and
/// leaves live entries readable.
#[tokio::test]
async fn compact_removes_tombstones_but_keeps_refusing_stale_renders() {
    let dir = tempfile::tempdir().unwrap();
    let cache = cache_in(dir.path());
    let _running = cache.regen_running();
    let (gone, live) = (page_key("gone"), page_key("live"));
    cache.advance_to(commit_version(2));
    let stale = cache.begin_render();
    cache.write(&live, 3, b"live".to_vec()).await.unwrap();
    cache.evict(&gone, 4).await.unwrap();
    let tombstone_file = dir.path().join(&gone.0);
    assert!(
        tombstone_file.exists(),
        "the eviction left a tombstone file"
    );

    cache.compact().await.unwrap();

    assert!(!tombstone_file.exists(), "compaction removed the tombstone");
    assert_eq!(cache.blobs().get(&live).await.unwrap(), b"live");
    assert!(
        !stale.fill(&gone, b"stale".to_vec()).await.unwrap(),
        "a render the tombstone refused is still refused"
    );
    assert!(cache.blobs().get(&gone).await.is_err());
}

/// Delegates to a local-FS store, counting `compact_tombstones` calls (and the prefix they
/// targeted), and failing the first `failing_compactions` of them.
struct CountingBlobs {
    inner: LocalFsBlobStore,
    compactions: AtomicUsize,
    failing_compactions: AtomicUsize,
    prefixes: Mutex<Vec<String>>,
}

#[async_trait]
impl BlobStore for CountingBlobs {
    async fn put(&self, key: &BlobKey, bytes: Vec<u8>) -> CoreResult<()> {
        self.inner.put(key, bytes).await
    }
    async fn get(&self, key: &BlobKey) -> CoreResult<Vec<u8>> {
        self.inner.get(key).await
    }
    async fn delete(&self, key: &BlobKey) -> CoreResult<()> {
        self.inner.delete(key).await
    }
    async fn exists(&self, key: &BlobKey) -> CoreResult<bool> {
        self.inner.exists(key).await
    }
    async fn delete_prefix(&self, prefix: &BlobKey) -> CoreResult<()> {
        self.inner.delete_prefix(prefix).await
    }
    async fn list_prefix(&self, prefix: &BlobKey) -> CoreResult<Vec<BlobKey>> {
        self.inner.list_prefix(prefix).await
    }
    async fn put_versioned(
        &self,
        key: &BlobKey,
        version: CellVersion,
        write: CellWrite,
    ) -> CoreResult<bool> {
        self.inner.put_versioned(key, version, write).await
    }
    async fn invalidate_prefix(
        &self,
        prefix: &BlobKey,
        how: PrefixInvalidation,
    ) -> CoreResult<CellVersion> {
        self.inner.invalidate_prefix(prefix, how).await
    }
    async fn compact_tombstones(&self, prefix: &BlobKey) -> CoreResult<()> {
        self.prefixes.lock().unwrap().push(prefix.0.clone());
        let failed = self
            .failing_compactions
            .try_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1))
            .is_ok();
        if failed {
            return Err(CoreError::Store("injected compaction failure".to_owned()));
        }
        self.compactions.fetch_add(1, Ordering::SeqCst);
        self.inner.compact_tombstones(prefix).await
    }
}

/// A change the loop applies without touching the store (a comment has no cached page).
fn comment_change(version: u64) -> FeedEvent {
    FeedEvent::Change(Change {
        version,
        kind: ChangeKind::Update,
        type_name: TypeName::from(COMMENT_TYPE),
        object_id: ObjectId(1),
        fields: None,
        origin: None,
    })
}

/// Run a regen loop over `events` (it returns once they are all applied).
async fn run_loop(blobs: &Arc<CountingBlobs>, dir: &Path, events: Vec<FeedEvent>) {
    let store: Arc<dyn RhypeStore> =
        Arc::new(EmbeddedStore::open(dir.join("db")).expect("open embedded store"));
    let engine = ServeEngine::new(store, blobs.clone(), Arc::new(NoCustomBlocks));
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    for event in events {
        tx.send(event).expect("queue an event");
    }
    drop(tx);
    engine
        .run_regen(RegenFeed {
            stream: Box::pin(UnboundedReceiverStream::new(rx)),
        })
        .await
        .expect("the regen loop");
}

/// The loop compacts the cache's tombstones once per [`COMPACT_EVERY`] applied changes,
/// over the whole cache prefix, and a failed compaction neither stops the loop nor skips
/// the changes after it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_regen_loop_compacts_every_compact_every_changes() {
    let dir = tempfile::tempdir().unwrap();
    let blobs = Arc::new(CountingBlobs {
        inner: LocalFsBlobStore::new(dir.path().join("blobs")),
        compactions: AtomicUsize::new(0),
        failing_compactions: AtomicUsize::new(0),
        prefixes: Mutex::new(Vec::new()),
    });
    let every = COMPACT_EVERY;

    run_loop(&blobs, dir.path(), (1..every).map(comment_change).collect()).await;
    assert_eq!(
        blobs.compactions.load(Ordering::SeqCst),
        0,
        "one change short of COMPACT_EVERY does not compact"
    );

    // The first compaction fails; the loop carries on, compacts again after the next
    // COMPACT_EVERY changes, and still applies the delete queued last.
    blobs.failing_compactions.store(1, Ordering::SeqCst);
    let gone = cache_key("/gone");
    blobs
        .put(&gone, b"the deleted post".to_vec())
        .await
        .unwrap();
    let mut events: Vec<FeedEvent> = (1..=2 * every).map(comment_change).collect();
    events.push(FeedEvent::Change(Change {
        version: 2 * every + 1,
        kind: ChangeKind::Delete,
        type_name: TypeName::from(POST_TYPE),
        object_id: ObjectId(1),
        fields: Some(serde_json::json!({ "slug": "gone" })),
        origin: None,
    }));
    run_loop(&blobs, dir.path(), events).await;

    assert_eq!(
        *blobs.prefixes.lock().unwrap(),
        [CACHE_PREFIX, CACHE_PREFIX],
        "two attempts, each over the whole cache"
    );
    assert_eq!(blobs.compactions.load(Ordering::SeqCst), 1);
    assert!(
        blobs.get(&gone).await.is_err(),
        "the change after a failed compaction was still applied"
    );
}
