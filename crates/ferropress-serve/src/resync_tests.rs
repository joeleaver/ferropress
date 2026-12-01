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

use ferropress_blob_localfs::LocalFsBlobStore;
use ferropress_core::error::{CoreError, Result as CoreResult};
use ferropress_core::ports::BlobStore;
use ferropress_core::query::{Edge, FeedEvent, FilterSpec, ScoredId, SubscribeFilter, VectorQuery};
use ferropress_core::store::RhypeStore;
use ferropress_core::value::{FieldMap, Object, ObjectId, TypeName, Value};
use ferropress_core::{POST_TYPE, SETTING_TYPE, Status, TAXONOMY_TYPE, TERM_TYPE};
use ferropress_render::NoCustomBlocks;
use ferropress_store_embedded::EmbeddedStore;

use crate::settings::{SettingsHandle, load_site_settings};
use crate::taxonomies::{TaxonomyHandle, load_taxonomies};
use crate::{ServeEngine, cache_key};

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
    fn open(dir: &Path) -> Arc<Self> {
        let inner: Arc<dyn RhypeStore> =
            Arc::new(EmbeddedStore::open(dir.join("db")).expect("open embedded store"));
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
    for _ in 0..200 {
        if cond().await {
            return;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("timed out waiting for: {what}");
}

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
) {
    let gap = GapStore::open(dir);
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
    let engine = ServeEngine::new(
        Arc::clone(&store),
        Arc::clone(&blobs),
        Arc::new(NoCustomBlocks),
    )
    .with_settings(settings.clone())
    .with_taxonomies(taxonomies.clone());
    let engine = Arc::new(engine);
    tokio::spawn(async move { engine.regen_loop().await });
    // The loop subscribes asynchronously, so a write can race its subscription:
    // keep making real changes until one is delivered and the page is cached.
    let post = seed_post(&store, "hello").await;
    let mut cached = false;
    for i in 0..200u32 {
        let mut patch: HashMap<String, Value> = HashMap::new();
        patch.insert("title".to_owned(), s(&format!("touch {i}")));
        store
            .update(&TypeName::from(POST_TYPE), post, patch)
            .await
            .expect("touch");
        tokio::time::sleep(Duration::from_millis(25)).await;
        if blobs.exists(&cache_key("/hello")).await.expect("exists") {
            cached = true;
            break;
        }
    }
    assert!(
        cached,
        "the live loop must prerender the post before the gap"
    );
    (gap, store, blobs, settings, taxonomies, title, tags)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn resync_rebuilds_every_handle_and_drops_the_cache_after_a_gap() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (gap, store, blobs, settings, taxonomies, title, tags) = boot_with_gap(dir.path()).await;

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
async fn resync_retries_until_the_store_reads_succeed() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (gap, store, _blobs, _settings, taxonomies, _title, tags) = boot_with_gap(dir.path()).await;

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
