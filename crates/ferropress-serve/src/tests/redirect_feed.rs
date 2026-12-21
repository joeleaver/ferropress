//! The live redirect table keeps up with the store however far behind the regen loop is.
//!
//! The regen loop applies changes one at a time, and a content change costs it several
//! durable cache writes (the page, the feed, the sitemap, the archives...). After a burst of
//! content writes it can be seconds or minutes behind the store. Redirects written after
//! that burst must still be served as soon as they are committed: no render bakes the
//! redirect table, so nothing about it has to wait for the cache.

use std::sync::atomic::Ordering;
use std::time::Duration;

use async_trait::async_trait;
use ferropress_core::error::Result as CoreResult;
use ferropress_core::ports::{BlobKey, CellVersion, CellWrite, PrefixInvalidation};
use ferropress_core::query::FeedEvent;
use tokio::sync::{Notify, watch};
use tokio_stream::wrappers::UnboundedReceiverStream;

use super::counting_store::CountingStore;
use super::*;
use crate::redirects::RedirectTarget;
use crate::{RedirectHandle, RegenFeed, ResyncBackoff};

/// A [`BlobStore`] whose versioned writes (every regen-loop cache write and eviction) park
/// while it is wedged, as a cache disk that has fallen far behind would hold the loop.
pub(super) struct WedgedBlobs {
    inner: Arc<dyn BlobStore>,
    pub(super) wedged: watch::Sender<bool>,
    pub(super) parked: Notify,
}

impl WedgedBlobs {
    pub(super) fn new(inner: Arc<dyn BlobStore>) -> Arc<Self> {
        Arc::new(Self {
            inner,
            wedged: watch::Sender::new(false),
            parked: Notify::new(),
        })
    }

    async fn hold(&self) {
        let mut wedged = self.wedged.subscribe();
        if *wedged.borrow_and_update() {
            self.parked.notify_one();
            let _ = wedged.wait_for(|w| !*w).await;
        }
    }
}

#[async_trait]
impl BlobStore for WedgedBlobs {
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
        self.hold().await;
        self.inner.put_versioned(key, version, write).await
    }
    async fn invalidate_prefix(
        &self,
        prefix: &BlobKey,
        how: PrefixInvalidation,
    ) -> CoreResult<CellVersion> {
        self.hold().await;
        self.inner.invalidate_prefix(prefix, how).await
    }
    async fn compact_tombstones(&self, prefix: &BlobKey, below: CellVersion) -> CoreResult<()> {
        self.inner.compact_tombstones(prefix, below).await
    }
}

async fn seed_redirect(store: &Arc<dyn RhypeStore>, from: &str, to: &str) {
    let mut fields: HashMap<String, Value> = HashMap::new();
    fields.insert("from_path".to_owned(), Value::String(from.to_owned()));
    fields.insert("to_path".to_owned(), Value::String(to.to_owned()));
    fields.insert("status_code".to_owned(), Value::U32(301));
    store
        .create(&TypeName::from(REDIRECT_TYPE), fields)
        .await
        .expect("seeding a redirect must succeed");
}

/// Wait (up to ten seconds) for `handle` to serve a redirect from `path`, as the follower
/// reloads the table off its feed.
pub(super) async fn served_soon(handle: &RedirectHandle, path: &str) -> Option<RedirectTarget> {
    for _ in 0..2000 {
        if let Some(target) = handle.lookup(path) {
            return Some(target);
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    None
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_redirect_is_served_while_the_regen_loop_is_still_on_earlier_changes() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (store, inner, _theme) = boot(dir.path());
    let wedge = WedgedBlobs::new(inner);
    let blobs: Arc<dyn BlobStore> = wedge.clone();
    let redirects = RedirectHandle::default();
    let engine = Arc::new(
        ServeEngine::new(Arc::clone(&store), blobs, Arc::new(NoCustomBlocks))
            .with_redirects(redirects.clone()),
    );
    let feed = engine.start_regen().await.expect("start the regen loop");
    let regen = tokio::spawn({
        let engine = Arc::clone(&engine);
        async move { engine.run_regen(feed).await }
    });

    // A post is published and the loop starts on its cache work, which does not finish:
    // the loop is now behind the store, as after a burst of content writes.
    wedge.wedged.send_replace(true);
    seed_post(&store, "hello", Status::Published).await;
    wedge.parked.notified().await;

    // A redirect committed now is served now, not once the loop has caught up.
    seed_redirect(&store, "/old-hello", "/hello").await;
    let served = served_soon(&redirects, "/old-hello")
        .await
        .expect("the redirect must not wait for the regen loop's cache work");
    assert_eq!((served.to.as_str(), served.status), ("/hello", 301));

    wedge.wedged.send_replace(false);
    regen.abort();
}

#[tokio::test]
async fn a_burst_of_queued_redirect_changes_costs_one_reload() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (inner, _blobs, _theme) = boot(dir.path());
    let counting = Arc::new(CountingStore {
        inner,
        writes: Default::default(),
        scans: Default::default(),
        id_reads: Default::default(),
    });
    let store: Arc<dyn RhypeStore> = counting.clone();

    // 556 redirects committed in a burst, every change already queued on the feed, with a
    // gap report among them.
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    for i in 0..556u64 {
        seed_redirect(&store, &format!("/old-{i}"), "/new").await;
        tx.send(FeedEvent::Change(Change {
            version: i + 1,
            kind: ChangeKind::Create,
            type_name: TypeName::from(REDIRECT_TYPE),
            object_id: ObjectId(i + 1),
            fields: None,
            origin: None,
        }))
        .expect("queue the change");
        if i == 300 {
            tx.send(FeedEvent::Resync {
                reason: "test gap".to_owned(),
            })
            .expect("queue the gap");
        }
    }
    drop(tx);
    let scans_before = counting.scans.load(Ordering::SeqCst);

    let redirects = RedirectHandle::default();
    crate::redirect_feed::follow(
        &store,
        &redirects,
        Box::pin(UnboundedReceiverStream::new(rx)),
        ResyncBackoff::default(),
        &crate::health::Stalls::default(),
    )
    .await;

    assert_eq!(
        counting.scans.load(Ordering::SeqCst) - scans_before,
        1,
        "everything queued is covered by one reload"
    );
    assert_eq!(redirects.current().len(), 556);
    assert_eq!(redirects.lookup("/old-555").expect("served").to, "/new");
}

/// A follower that stops while the loop runs would leave the redirect table frozen with
/// nothing to say so. Its feed ending must end the regen loop with an error, as a dead loop
/// is surfaced: the cache clock is poisoned, so request renders stop filling the cache.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_regen_loop_fails_when_the_redirect_feed_ends() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (store, blobs, _theme) = boot(dir.path());
    let engine = ServeEngine::new(Arc::clone(&store), blobs, Arc::new(NoCustomBlocks))
        .with_redirects(RedirectHandle::default());

    // The loop's own feed stays open (its sender is held); the redirect feed ends at once.
    let (_loop_tx, loop_rx) = tokio::sync::mpsc::unbounded_channel::<FeedEvent>();
    let (redirect_tx, redirect_rx) = tokio::sync::mpsc::unbounded_channel::<FeedEvent>();
    drop(redirect_tx);
    let result = tokio::time::timeout(
        Duration::from_secs(10),
        engine.run_regen(RegenFeed {
            stream: Box::pin(UnboundedReceiverStream::new(loop_rx)),
            redirects: Some(Box::pin(UnboundedReceiverStream::new(redirect_rx))),
            media_aliases: None,
            site_files: None,
            running: engine.prerender_cache().regen_running(),
        }),
    )
    .await
    .expect("the regen loop must not keep running once the redirect feed has ended");

    assert!(result.is_err(), "a stopped redirect follower is an error");
    assert_eq!(
        engine.prerender_cache().begin_render().tag(),
        None,
        "the loop ended as a dead loop does: the cache clock is poisoned"
    );
}
