//! The liveness probe (`/healthz`) and the readiness probe (`/readyz`) in each state of the
//! regen loop (see `crate::health`): healthy, stalled by a store outage, and ended.
//!
//! The point of the split is the stall: a short store outage stalls every instance's regen
//! loop at once, so it must take them out of rotation (readiness) without restarting them
//! all (liveness), since a restart during the outage would fail at boot.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use futures_core::stream::BoxStream;
use tokio::sync::mpsc;
use tokio_stream::StreamExt as _;
use tokio_stream::wrappers::UnboundedReceiverStream;

use ferropress_core::error::{CoreError, Result as CoreResult};
use ferropress_core::query::{FeedEvent, FilterSpec, ScoredId, SubscribeFilter, VectorQuery};
use ferropress_core::txn::{Transaction, TxnCommitted};
use ferropress_core::value::{FieldMap, Object};
use ferropress_serve::ResyncBackoff;

use super::live_site::{boot_live, boot_live_with_backoff};
use super::*;

/// How long a test waits for the regen loop to reach a state before failing.
const SETTLE: Duration = Duration::from_secs(10);

/// Both probes on one state: `(liveness, readiness)`, each `(status, body)`.
async fn probes(state: &AppState) -> ((StatusCode, String), (StatusCode, String)) {
    (get(state, "/healthz").await, get(state, "/readyz").await)
}

fn ok() -> (StatusCode, String) {
    (StatusCode::OK, "ok".to_owned())
}

fn unavailable(reason: &str) -> (StatusCode, String) {
    (StatusCode::SERVICE_UNAVAILABLE, reason.to_owned())
}

/// Ask `/readyz` until it answers `want`, failing the test after [`SETTLE`].
async fn until_ready_is(state: &AppState, want: (StatusCode, String)) {
    let deadline = Instant::now() + SETTLE;
    loop {
        let got = get(state, "/readyz").await;
        if got == want {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "/readyz never answered {want:?}; last answer {got:?}"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

/// A site with no regen loop at all is healthy and ready.
#[tokio::test]
async fn both_probes_pass_without_a_regen_loop() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (_store, state) = boot_state(tmp.path());
    assert_eq!(probes(&state).await, (ok(), ok()));
}

/// A running regen loop that applies changes as they come: alive and ready.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn both_probes_pass_while_the_regen_loop_runs() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let site = boot_live(tmp.path()).await;
    assert_eq!(probes(&site.state).await, (ok(), ok()));
}

/// Once the regen loop is gone nothing keeps the site current, and nothing in the process
/// brings it back: both probes fail, so the instance is taken out of rotation and
/// restarted.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn both_probes_fail_once_the_regen_loop_has_ended() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let mut site = boot_live(tmp.path()).await;
    assert_eq!(probes(&site.state).await, (ok(), ok()));

    site.end_regen().await;
    assert_eq!(
        probes(&site.state).await,
        (
            unavailable("regen loop ended"),
            unavailable("regen loop ended")
        )
    );
}

/// A store outage during a gap rebuild stalls the loop: the instance is not ready (its
/// live state lags the store) but stays alive, since the loop recovers by itself once the
/// store is back, and does.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stalled_regen_loop_is_alive_but_not_ready_until_it_recovers() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let store = Arc::new(OutageStore::new());
    let fast = ResyncBackoff {
        first: Duration::from_millis(1),
        max: Duration::from_millis(10),
    };
    let site = boot_live_with_backoff(tmp.path(), store.clone(), fast).await;
    assert_eq!(probes(&site.state).await, (ok(), ok()));

    store.set_down(true);
    store.report_gap();
    until_ready_is(&site.state, unavailable("regen loop stalled")).await;
    assert_eq!(
        probes(&site.state).await,
        (ok(), unavailable("regen loop stalled")),
        "a stall fails readiness only: liveness must not restart an instance that recovers \
         by itself"
    );

    store.set_down(false);
    until_ready_is(&site.state, ok()).await;
    assert_eq!(probes(&site.state).await, (ok(), ok()));
}

/// An in-memory store that can be taken down (every read fails, as when the server is
/// unreachable) and can report a gap on the regen loop's feed, which makes the loop
/// rebuild from the store.
pub(super) struct OutageStore {
    inner: EmbeddedStore,
    pub(super) down: AtomicBool,
    /// One sender per whole-store subscription (the regen loop's feed), for
    /// [`Self::report_gap`].
    gaps: Mutex<Vec<mpsc::UnboundedSender<FeedEvent>>>,
}

impl OutageStore {
    pub(super) fn new() -> Self {
        Self {
            inner: EmbeddedStore::open_in_memory().expect("open in-memory store"),
            down: AtomicBool::new(false),
            gaps: Mutex::new(Vec::new()),
        }
    }

    fn set_down(&self, down: bool) {
        self.down.store(down, Ordering::SeqCst);
    }

    /// Report a gap on every whole-store feed, as a store does after a reconnect.
    fn report_gap(&self) {
        let senders = self.gaps.lock().expect("gap senders");
        assert!(
            !senders.is_empty(),
            "no whole-store feed to report a gap on"
        );
        for sender in senders.iter() {
            sender
                .send(FeedEvent::Resync {
                    reason: "the test store reconnected".to_owned(),
                })
                .expect("the feed is still open");
        }
    }

    /// `Err` while the store is down.
    fn reachable(&self) -> CoreResult<()> {
        if self.down.load(Ordering::SeqCst) {
            Err(CoreError::Store("the test store is down".to_owned()))
        } else {
            Ok(())
        }
    }
}

#[async_trait]
impl RhypeStore for OutageStore {
    async fn create(&self, t: &TypeName, f: FieldMap) -> CoreResult<ObjectId> {
        self.reachable()?;
        self.inner.create(t, f).await
    }
    async fn create_batch(&self, t: &TypeName, r: Vec<FieldMap>) -> CoreResult<Vec<ObjectId>> {
        self.reachable()?;
        self.inner.create_batch(t, r).await
    }
    async fn transaction(&self, txn: Transaction) -> CoreResult<TxnCommitted> {
        self.reachable()?;
        self.inner.transaction(txn).await
    }
    async fn get(&self, t: &TypeName, id: ObjectId) -> CoreResult<Object> {
        self.reachable()?;
        self.inner.get(t, id).await
    }
    async fn get_many(&self, t: &TypeName, ids: &[ObjectId]) -> CoreResult<Vec<Object>> {
        self.reachable()?;
        self.inner.get_many(t, ids).await
    }
    async fn scan(&self, t: &TypeName) -> CoreResult<Vec<Object>> {
        self.reachable()?;
        self.inner.scan(t).await
    }
    async fn update(&self, t: &TypeName, id: ObjectId, p: FieldMap) -> CoreResult<()> {
        self.reachable()?;
        self.inner.update(t, id, p).await
    }
    async fn delete(&self, t: &TypeName, id: ObjectId) -> CoreResult<()> {
        self.reachable()?;
        self.inner.delete(t, id).await
    }
    async fn link(&self, from: &Edge, to: ObjectId, f: FieldMap) -> CoreResult<()> {
        self.reachable()?;
        self.inner.link(from, to, f).await
    }
    async fn unlink(&self, from: &Edge, to: ObjectId) -> CoreResult<()> {
        self.reachable()?;
        self.inner.unlink(from, to).await
    }
    async fn get_links(&self, from: &Edge) -> CoreResult<Vec<(ObjectId, FieldMap)>> {
        self.reachable()?;
        self.inner.get_links(from).await
    }
    async fn get_links_many(
        &self,
        t: &TypeName,
        ids: &[ObjectId],
        field: &str,
    ) -> CoreResult<Vec<Vec<ObjectId>>> {
        self.reachable()?;
        self.inner.get_links_many(t, ids, field).await
    }
    async fn filter(&self, spec: FilterSpec) -> CoreResult<Vec<Object>> {
        self.reachable()?;
        self.inner.filter(spec).await
    }
    async fn vector_search(&self, q: VectorQuery) -> CoreResult<Vec<ScoredId>> {
        self.reachable()?;
        self.inner.vector_search(q).await
    }
    fn semantic_search(&self) -> bool {
        self.inner.semantic_search()
    }
    async fn head_version(&self) -> CoreResult<u64> {
        self.reachable()?;
        self.inner.head_version().await
    }
    async fn subscribe(&self, f: SubscribeFilter) -> CoreResult<BoxStream<'static, FeedEvent>> {
        self.reachable()?;
        let whole_store = f.type_name.is_none() && f.object_id.is_none();
        let feed = self.inner.subscribe(f).await?;
        if !whole_store {
            return Ok(feed);
        }
        let (sender, gaps) = mpsc::unbounded_channel();
        self.gaps.lock().expect("gap senders").push(sender);
        Ok(Box::pin(feed.merge(UnboundedReceiverStream::new(gaps))))
    }
}
