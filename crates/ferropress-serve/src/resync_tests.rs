//! The regen loop's response to a change-feed gap: every write hidden by the gap
//! must be reflected once the store reports [`FeedEvent::Resync`].
//!
//! [`GapStore`] wraps the embedded store and simulates a lossy feed: while a gap
//! is open, its subscription silently DROPS every change (exactly what a remote
//! feed loses across a reconnect), and it closes the gap by yielding `Resync`.
//! The gap is closed in band: the test writes a sentinel `Setting`, and the
//! forwarder turns that change into the `Resync`, so the Resync is ordered after
//! every dropped change without any timing assumption.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use async_trait::async_trait;
use futures_core::stream::BoxStream;
use tokio_stream::StreamExt;
use tokio_stream::wrappers::UnboundedReceiverStream;

use super::ResyncBackoff;
use ferropress_blob_localfs::LocalFsBlobStore;
use ferropress_core::error::{CoreError, Result as CoreResult};
use ferropress_core::ports::{BlobKey, BlobStore, CellVersion, CellWrite, PrefixInvalidation};
use ferropress_core::query::{
    Change, ChangeKind, Edge, FeedEvent, FilterSpec, ScoredId, SubscribeFilter, VectorQuery,
};
use ferropress_core::store::RhypeStore;
use ferropress_core::txn::{Transaction, TxnCommitted};
use ferropress_core::value::{FieldMap, Object, ObjectId, TypeName, Value};
use ferropress_core::{POST_TYPE, SETTING_TYPE, Status, TAXONOMY_TYPE, TERM_TYPE};
use ferropress_render::NoCustomBlocks;
use ferropress_store_embedded::EmbeddedStore;

use crate::search::{Query, SearchIndexHandle};
use crate::settings::{SettingsHandle, load_site_settings};
use crate::taxonomies::{TaxonomyHandle, load_taxonomies};
use crate::{RegenFeed, ServeEngine, cache_key};

/// The sentinel setting key whose change closes the simulated gap.
const GAP_END_KEY: &str = "test.gap_end";

/// A delegating store whose feed can be made lossy (see the module docs), and
/// whose `scan` can be made to fail a set number of times (to exercise the
/// rebuild's retry).
struct GapStore {
    inner: Arc<dyn RhypeStore>,
    dropping: Arc<AtomicBool>,
    failing_scans: AtomicUsize,
}

impl GapStore {
    fn open() -> Arc<Self> {
        let inner: Arc<dyn RhypeStore> =
            Arc::new(EmbeddedStore::open_in_memory().expect("open in-memory store"));
        Arc::new(Self {
            inner,
            dropping: Arc::new(AtomicBool::new(false)),
            failing_scans: AtomicUsize::new(0),
        })
    }
}

#[async_trait]
impl RhypeStore for GapStore {
    async fn create(&self, t: &TypeName, f: FieldMap) -> CoreResult<ObjectId> {
        self.inner.create(t, f).await
    }
    async fn create_batch(&self, t: &TypeName, r: Vec<FieldMap>) -> CoreResult<Vec<ObjectId>> {
        self.inner.create_batch(t, r).await
    }
    async fn get(&self, t: &TypeName, id: ObjectId) -> CoreResult<Object> {
        self.inner.get(t, id).await
    }
    async fn get_many(&self, t: &TypeName, ids: &[ObjectId]) -> CoreResult<Vec<Object>> {
        self.inner.get_many(t, ids).await
    }
    async fn scan(&self, t: &TypeName) -> CoreResult<Vec<Object>> {
        let failed = self
            .failing_scans
            .try_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1))
            .is_ok();
        if failed {
            return Err(CoreError::Store("injected scan failure".to_owned()));
        }
        self.inner.scan(t).await
    }
    async fn update(&self, t: &TypeName, id: ObjectId, p: FieldMap) -> CoreResult<()> {
        self.inner.update(t, id, p).await
    }
    async fn transaction(&self, txn: Transaction) -> CoreResult<TxnCommitted> {
        self.inner.transaction(txn).await
    }
    async fn delete(&self, t: &TypeName, id: ObjectId) -> CoreResult<()> {
        self.inner.delete(t, id).await
    }
    async fn link(&self, from: &Edge, to: ObjectId, f: FieldMap) -> CoreResult<()> {
        self.inner.link(from, to, f).await
    }
    async fn unlink(&self, from: &Edge, to: ObjectId) -> CoreResult<()> {
        self.inner.unlink(from, to).await
    }
    async fn get_links(&self, from: &Edge) -> CoreResult<Vec<(ObjectId, FieldMap)>> {
        self.inner.get_links(from).await
    }
    async fn get_links_many(
        &self,
        t: &TypeName,
        ids: &[ObjectId],
        field: &str,
    ) -> CoreResult<Vec<Vec<ObjectId>>> {
        self.inner.get_links_many(t, ids, field).await
    }
    async fn filter(&self, spec: FilterSpec) -> CoreResult<Vec<Object>> {
        self.inner.filter(spec).await
    }
    async fn vector_search(&self, q: VectorQuery) -> CoreResult<Vec<ScoredId>> {
        self.inner.vector_search(q).await
    }
    fn semantic_search(&self) -> bool {
        self.inner.semantic_search()
    }
    async fn head_version(&self) -> ferropress_core::error::Result<u64> {
        self.inner.head_version().await
    }
    async fn subscribe(&self, f: SubscribeFilter) -> CoreResult<BoxStream<'static, FeedEvent>> {
        let mut inner = self.inner.subscribe(f).await?;
        let dropping = Arc::clone(&self.dropping);
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        tokio::spawn(async move {
            while let Some(item) = inner.next().await {
                let out = match item {
                    FeedEvent::Change(c) if dropping.load(Ordering::SeqCst) => {
                        let is_gap_end = c
                            .fields
                            .as_ref()
                            .and_then(|f| f.get("key"))
                            .and_then(|k| k.as_str())
                            == Some(GAP_END_KEY);
                        if !is_gap_end {
                            continue; // lost in the gap
                        }
                        dropping.store(false, Ordering::SeqCst);
                        FeedEvent::Resync {
                            reason: "test gap closed".to_owned(),
                        }
                    }
                    other => other,
                };
                if tx.send(out).is_err() {
                    break;
                }
            }
        });
        Ok(Box::pin(UnboundedReceiverStream::new(rx)))
    }
}

fn s(v: &str) -> Value {
    Value::String(v.to_owned())
}

async fn create(store: &Arc<dyn RhypeStore>, ty: &str, fields: &[(&str, Value)]) -> ObjectId {
    let map: HashMap<String, Value> = fields
        .iter()
        .map(|(k, v)| ((*k).to_owned(), v.clone()))
        .collect();
    store
        .create(&TypeName::from(ty), map)
        .await
        .expect("create")
}

async fn seed_post(store: &Arc<dyn RhypeStore>, slug: &str) -> ObjectId {
    let tree = ferropress_core::BlockTree::from_blocks(Vec::new())
        .to_json_value()
        .expect("block tree serializes");
    create(
        store,
        POST_TYPE,
        &[
            ("slug", s(slug)),
            ("status", s(Status::Published.as_str())),
            ("title", s("Before the gap")),
            ("post_type", s("post")),
            ("block_tree", Value::Json(tree)),
        ],
    )
    .await
}

async fn seed_setting(store: &Arc<dyn RhypeStore>, key: &str, json: &str) -> ObjectId {
    create(
        store,
        SETTING_TYPE,
        &[
            ("key", s(key)),
            ("value", s(json)),
            ("autoload", Value::Bool(true)),
        ],
    )
    .await
}

async fn seed_term(store: &Arc<dyn RhypeStore>, taxonomy: ObjectId, slug: &str) -> ObjectId {
    let meta = Value::Json(serde_json::json!({}));
    let term = create(
        store,
        TERM_TYPE,
        &[
            ("slug", s(slug)),
            ("name", s(slug)),
            ("description", s("")),
            ("plaintext", s(slug)),
            ("meta", meta),
        ],
    )
    .await;
    let edge = Edge {
        type_name: TypeName::from(TERM_TYPE),
        id: term,
        field: "taxonomy".to_owned(),
    };
    store
        .link(&edge, taxonomy, HashMap::new())
        .await
        .expect("link");
    term
}

/// Wait (bounded) until `cond` holds; the loop applies events asynchronously.
async fn eventually(what: &str, mut cond: impl AsyncFnMut() -> bool) {
    for _ in 0..1000 {
        if cond().await {
            return;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    panic!("timed out waiting for: {what}");
}

/// Retries a millisecond apart: the tests count the attempts, not how long they took.
const FAST_BACKOFF: ResyncBackoff = ResyncBackoff {
    first: Duration::from_millis(1),
    max: Duration::from_millis(4),
};

/// Boot a regen loop over a [`GapStore`] with live settings + taxonomy handles,
/// a published post (cached) and a `tags` taxonomy; returns everything a test
/// drives.
async fn boot_with_gap(
    dir: &Path,
) -> (
    Arc<GapStore>,
    Arc<dyn RhypeStore>,
    Arc<dyn BlobStore>,
    SettingsHandle,
    TaxonomyHandle,
    ObjectId,
    ObjectId,
    SearchIndexHandle,
) {
    let gap = GapStore::open();
    let store: Arc<dyn RhypeStore> = gap.clone();
    let blobs: Arc<dyn BlobStore> = Arc::new(LocalFsBlobStore::new(dir.join("blobs")));
    let title = seed_setting(&store, "site.title", "\"Old title\"").await;
    let tags = create(
        &store,
        TAXONOMY_TYPE,
        &[
            ("key", s("tags")),
            ("label", s("Tags")),
            ("hierarchical", Value::Bool(false)),
            ("multiple", Value::Bool(true)),
            ("meta", Value::Json(serde_json::json!({}))),
        ],
    )
    .await;
    let settings = SettingsHandle::new(load_site_settings(&store).await.expect("settings"));
    let taxonomies = TaxonomyHandle::new(load_taxonomies(&store).await.expect("taxonomies"));
    // Loaded by `start_regen`, as in the server.
    let search = SearchIndexHandle::default();
    let engine = ServeEngine::new(
        Arc::clone(&store),
        Arc::clone(&blobs),
        Arc::new(NoCustomBlocks),
    )
    .with_settings(settings.clone())
    .with_taxonomies(taxonomies.clone())
    .with_search_index(search.clone())
    .with_resync_backoff(FAST_BACKOFF);
    let engine = Arc::new(engine);
    // Subscribed before the post is written, so its change is on the feed.
    let feed = engine.start_regen().await.expect("start regen");
    tokio::spawn(async move { engine.run_regen(feed).await });
    seed_post(&store, "hello").await;
    eventually(
        "the live loop prerendered the post before the gap",
        async || blobs.exists(&cache_key("/hello")).await.expect("exists"),
    )
    .await;
    (gap, store, blobs, settings, taxonomies, title, tags, search)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn resync_rebuilds_every_handle_and_drops_the_cache_after_a_gap() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (gap, store, blobs, settings, taxonomies, title, tags, _search) =
        boot_with_gap(dir.path()).await;

    // Open the gap: these writes never reach the loop as changes.
    gap.dropping.store(true, Ordering::SeqCst);
    let mut patch: HashMap<String, Value> = HashMap::new();
    patch.insert("value".to_owned(), s("\"New title\""));
    store
        .update(&TypeName::from(SETTING_TYPE), title, patch)
        .await
        .expect("retitle");
    let term = seed_term(&store, tags, "rust").await;
    seed_setting(&store, GAP_END_KEY, "true").await;

    eventually("the resync rebuilt the handles", async || {
        settings.current().title == "New title" && taxonomies.current().term(term.0).is_some()
    })
    .await;
    assert!(
        !blobs.exists(&cache_key("/hello")).await.expect("exists"),
        "every cached page must be dropped: the gap may have hidden a write to it"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn resync_rebuilds_the_search_index_after_a_gap() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (gap, store, _blobs, _settings, _taxonomies, _title, _tags, search) =
        boot_with_gap(dir.path()).await;
    let found = |words: &str| {
        search
            .rank_now(&Query::parse(words))
            .hits
            .into_iter()
            .map(|hit| hit.shown.path)
            .collect::<Vec<_>>()
    };
    assert_eq!(found("before gap"), ["/hello"], "indexed off the live feed");

    // In the gap: the post is unpublished and another published; neither change reaches
    // the loop.
    gap.dropping.store(true, Ordering::SeqCst);
    let hello = store
        .scan(&TypeName::from(POST_TYPE))
        .await
        .expect("scan")
        .into_iter()
        .find(|post| post.get("slug") == Some(&s("hello")))
        .expect("the seeded post")
        .id;
    let mut patch: HashMap<String, Value> = HashMap::new();
    patch.insert("status".to_owned(), s(Status::Draft.as_str()));
    store
        .update(&TypeName::from(POST_TYPE), hello, patch)
        .await
        .expect("unpublish");
    seed_post(&store, "after").await;
    seed_setting(&store, GAP_END_KEY, "true").await;

    eventually("the resync rebuilt the search index", async || {
        found("before gap") == ["/after"]
    })
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn resync_retries_until_the_store_reads_succeed() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (gap, store, _blobs, _settings, taxonomies, _title, tags, _search) =
        boot_with_gap(dir.path()).await;

    gap.dropping.store(true, Ordering::SeqCst);
    let term = seed_term(&store, tags, "retry").await;
    // The rebuild's first reads fail; it must keep trying, not give up stale.
    gap.failing_scans.store(3, Ordering::SeqCst);
    seed_setting(&store, GAP_END_KEY, "true").await;

    eventually("the resync succeeded after failed reads", async || {
        taxonomies.current().term(term.0).is_some()
    })
    .await;
    assert_eq!(
        gap.failing_scans.load(Ordering::SeqCst),
        0,
        "the failures were consumed"
    );
}

/// Local-FS blobs whose whole-cache invalidation (a rebuild's `invalidate_prefix`)
/// fails a set number of times, and which count the ones that
/// succeeded (one per rebuild). The regen loop's own cache writes and evictions
/// (`put_versioned`, `invalidate_prefix` with `OlderThan`) can be made to fail
/// a set number of times too.
struct FlakyBlobs {
    inner: LocalFsBlobStore,
    failing_drops: AtomicUsize,
    cache_drops: AtomicUsize,
    failing_writes: AtomicUsize,
}

/// Take one injected failure off `counter`, if any are left.
fn take_failure(counter: &AtomicUsize) -> bool {
    counter
        .try_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1))
        .is_ok()
}

impl FlakyBlobs {
    fn new(dir: &Path) -> Arc<Self> {
        Arc::new(Self {
            inner: LocalFsBlobStore::new(dir.join("blobs")),
            failing_drops: AtomicUsize::new(0),
            cache_drops: AtomicUsize::new(0),
            failing_writes: AtomicUsize::new(0),
        })
    }
}

#[async_trait]
impl BlobStore for FlakyBlobs {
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
        if take_failure(&self.failing_writes) {
            return Err(CoreError::Store("injected cache write failure".to_owned()));
        }
        self.inner.put_versioned(key, version, write).await
    }
    async fn invalidate_prefix(
        &self,
        prefix: &BlobKey,
        how: PrefixInvalidation,
    ) -> CoreResult<CellVersion> {
        // Only a whole-cache drop (`OlderThanBounded`, or `Everything` once the store went
        // back) is a rebuild's; a regen eviction (`OlderThan`) passes straight through.
        if matches!(how, PrefixInvalidation::OlderThan(_)) {
            if take_failure(&self.failing_writes) {
                return Err(CoreError::Store(
                    "injected cache eviction failure".to_owned(),
                ));
            }
            return self.inner.invalidate_prefix(prefix, how).await;
        }
        if take_failure(&self.failing_drops) {
            return Err(CoreError::Store("injected cache drop failure".to_owned()));
        }
        let floor = self.inner.invalidate_prefix(prefix, how).await?;
        self.cache_drops.fetch_add(1, Ordering::SeqCst);
        Ok(floor)
    }
    async fn compact_tombstones(&self, prefix: &BlobKey, below: CellVersion) -> CoreResult<()> {
        self.inner.compact_tombstones(prefix, below).await
    }
}

fn engine_over(store: &Arc<dyn RhypeStore>, blobs: &Arc<dyn BlobStore>) -> ServeEngine {
    ServeEngine::new(
        Arc::clone(store),
        Arc::clone(blobs),
        Arc::new(NoCustomBlocks),
    )
    .with_resync_backoff(FAST_BACKOFF)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn resync_retries_dropping_the_cache_until_it_succeeds() {
    let dir = tempfile::tempdir().expect("tempdir");
    let store: Arc<dyn RhypeStore> = GapStore::open();
    let flaky = FlakyBlobs::new(dir.path());
    let blobs: Arc<dyn BlobStore> = flaky.clone();
    blobs
        .put(&cache_key("/hello"), b"stale".to_vec())
        .await
        .expect("seed a cached page");

    // The first two drops fail; the rebuild must keep trying, never report the
    // cache dropped while stale pages are still in it.
    flaky.failing_drops.store(2, Ordering::SeqCst);
    engine_over(&store, &blobs).resync_all("test gap").await;
    assert_eq!(
        flaky.failing_drops.load(Ordering::SeqCst),
        0,
        "the failures were consumed"
    );
    assert!(
        !blobs.exists(&cache_key("/hello")).await.expect("exists"),
        "the stale page must be gone once the resync returns"
    );
}

/// Gap reports already queued behind the first fold into its rebuild: three
/// queued reports, with a change between them, cost one rebuild, not three.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn queued_gap_reports_cost_one_rebuild() {
    let dir = tempfile::tempdir().expect("tempdir");
    let store: Arc<dyn RhypeStore> = GapStore::open();
    let flaky = FlakyBlobs::new(dir.path());
    let blobs: Arc<dyn BlobStore> = flaky.clone();
    let post = seed_post(&store, "queued").await;

    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    let gap = |n: u32| FeedEvent::Resync {
        reason: format!("queued gap {n}"),
    };
    let change = FeedEvent::Change(Change {
        version: 1,
        kind: ChangeKind::Update,
        type_name: TypeName::from(POST_TYPE),
        object_id: post,
        fields: None,
        origin: None,
    });
    for event in [gap(1), change, gap(2), gap(3)] {
        tx.send(event).expect("queue an event");
    }
    // The feed ends after the queued events, so the loop returns once it has
    // handled them.
    drop(tx);

    let engine = engine_over(&store, &blobs);
    let feed = RegenFeed {
        stream: Box::pin(UnboundedReceiverStream::new(rx)),
        redirects: None,
        media_aliases: None,
        site_files: None,
        running: engine.prerender_cache().regen_running(),
    };
    engine.run_regen(feed).await.expect("the regen loop");
    assert_eq!(
        flaky.cache_drops.load(Ordering::SeqCst),
        1,
        "every queued gap report folds into one rebuild"
    );
}

/// A burst bigger than Tokio's cooperative budget (128 polls a task) is drained whole: a
/// channel-backed feed must not look empty halfway through it.
#[tokio::test]
async fn a_queued_burst_past_the_coop_budget_is_drained_whole() {
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    for version in 1..=1000 {
        tx.send(FeedEvent::Change(Change {
            version,
            kind: ChangeKind::Update,
            type_name: TypeName::from(POST_TYPE),
            object_id: ObjectId(1),
            fields: None,
            origin: None,
        }))
        .expect("queue a change");
    }
    let mut stream: BoxStream<'static, FeedEvent> = Box::pin(UnboundedReceiverStream::new(rx));
    let drained = super::drain_queued(&mut stream);
    assert_eq!(
        drained,
        super::Drained {
            resyncs: 0,
            changes: 1000,
            ended: false,
        }
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn startup_drops_the_prerender_cache_a_previous_run_left() {
    let dir = tempfile::tempdir().expect("tempdir");
    let store: Arc<dyn RhypeStore> = GapStore::open();
    let blobs: Arc<dyn BlobStore> = Arc::new(LocalFsBlobStore::new(dir.path().join("blobs")));
    // A page cached by the previous run; the store may have changed under it
    // while this instance was down, and no change event is owed for that.
    blobs
        .put(&cache_key("/hello"), b"from the previous run".to_vec())
        .await
        .expect("seed a cached page");
    let _feed = engine_over(&store, &blobs)
        .start_regen()
        .await
        .expect("start regen");
    assert!(
        !blobs.exists(&cache_key("/hello")).await.expect("exists"),
        "a cache that survived the restart must not be served"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn startup_leaves_no_gap_between_the_boot_load_and_the_feed() {
    let dir = tempfile::tempdir().expect("tempdir");
    let store: Arc<dyn RhypeStore> = GapStore::open();
    let blobs: Arc<dyn BlobStore> = Arc::new(LocalFsBlobStore::new(dir.path().join("blobs")));
    let title = seed_setting(&store, "site.title", "\"Boot title\"").await;
    let retitle = async |text: &str| {
        let mut patch: HashMap<String, Value> = HashMap::new();
        patch.insert("value".to_owned(), s(&format!("\"{text}\"")));
        store
            .update(&TypeName::from(SETTING_TYPE), title, patch)
            .await
            .expect("retitle");
    };

    // The composition root loads its handles first...
    let settings = SettingsHandle::new(load_site_settings(&store).await.expect("settings"));
    // ...and another writer changes the store before the feed is subscribed
    // (or while this instance was down): no event will ever carry this write.
    retitle("Written before the subscription").await;

    let engine = Arc::new(engine_over(&store, &blobs).with_settings(settings.clone()));
    let feed = engine.start_regen().await.expect("start regen");
    assert_eq!(
        settings.current().title,
        "Written before the subscription",
        "start_regen reloads after subscribing, so the earlier write is live before serving"
    );

    // A write after the subscription but before the loop runs waits in the feed.
    retitle("Written before the loop ran").await;
    let regen = Arc::clone(&engine);
    tokio::spawn(async move { regen.run_regen(feed).await });
    eventually("the buffered write was applied", async || {
        settings.current().title == "Written before the loop ran"
    })
    .await;
}

#[path = "apply_failure_tests.rs"]
mod apply_failure;

#[path = "health_tests.rs"]
mod health;

#[path = "head_floor_tests.rs"]
mod head_floor;
