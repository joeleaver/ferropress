//! A retry that cannot reach the store decides nothing and ends nothing: it tries again on
//! its schedule, and serves the revision it waits for once the store answers and the
//! revision loads.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use async_trait::async_trait;
use ferropress_core::error::{CoreError, Result};
use ferropress_core::ports::BlobStore;
use ferropress_core::query::{Edge, FeedEvent, FilterSpec, ScoredId, SubscribeFilter, VectorQuery};
use ferropress_core::txn::{Transaction, TxnCommitted};
use ferropress_core::value::{FieldMap, Object, ObjectId};
use futures_core::stream::BoxStream;

use super::*;
use crate::themes::live::retry::RetrySchedule;
use crate::themes::stored::blob_key;
use crate::themes::stored::tests::CSS;

/// A store whose reads fail as unreachable while it is down, counting each one refused.
struct ReadsDown {
    inner: Arc<dyn RhypeStore>,
    down: AtomicBool,
    refused: AtomicUsize,
}

impl ReadsDown {
    fn new(inner: Arc<dyn RhypeStore>) -> Self {
        Self {
            inner,
            down: AtomicBool::new(false),
            refused: AtomicUsize::new(0),
        }
    }

    fn set_down(&self, down: bool) {
        self.down.store(down, Ordering::SeqCst);
    }

    fn refused(&self) -> usize {
        self.refused.load(Ordering::SeqCst)
    }

    /// `Err` while the store is down.
    fn reachable(&self) -> Result<()> {
        if self.down.load(Ordering::SeqCst) {
            self.refused.fetch_add(1, Ordering::SeqCst);
            return Err(CoreError::Unavailable(
                "the test took the store down".into(),
            ));
        }
        Ok(())
    }
}

#[async_trait]
impl RhypeStore for ReadsDown {
    async fn create(&self, type_: &TypeName, fields: FieldMap) -> Result<ObjectId> {
        self.inner.create(type_, fields).await
    }
    async fn create_batch(&self, type_: &TypeName, rows: Vec<FieldMap>) -> Result<Vec<ObjectId>> {
        self.inner.create_batch(type_, rows).await
    }
    async fn transaction(&self, txn: Transaction) -> Result<TxnCommitted> {
        self.inner.transaction(txn).await
    }
    async fn get(&self, type_: &TypeName, id: ObjectId) -> Result<Object> {
        self.reachable()?;
        self.inner.get(type_, id).await
    }
    async fn get_many(&self, type_: &TypeName, ids: &[ObjectId]) -> Result<Vec<Object>> {
        self.reachable()?;
        self.inner.get_many(type_, ids).await
    }
    async fn scan(&self, type_: &TypeName) -> Result<Vec<Object>> {
        self.reachable()?;
        self.inner.scan(type_).await
    }
    async fn update(&self, type_: &TypeName, id: ObjectId, patch: FieldMap) -> Result<()> {
        self.inner.update(type_, id, patch).await
    }
    async fn delete(&self, type_: &TypeName, id: ObjectId) -> Result<()> {
        self.inner.delete(type_, id).await
    }
    async fn link(&self, from: &Edge, to: ObjectId, edge_fields: FieldMap) -> Result<()> {
        self.inner.link(from, to, edge_fields).await
    }
    async fn unlink(&self, from: &Edge, to: ObjectId) -> Result<()> {
        self.inner.unlink(from, to).await
    }
    async fn get_links(&self, from: &Edge) -> Result<Vec<(ObjectId, FieldMap)>> {
        self.reachable()?;
        self.inner.get_links(from).await
    }
    async fn get_links_many(
        &self,
        type_: &TypeName,
        ids: &[ObjectId],
        field: &str,
    ) -> Result<Vec<Vec<ObjectId>>> {
        self.reachable()?;
        self.inner.get_links_many(type_, ids, field).await
    }
    async fn filter(&self, spec: FilterSpec) -> Result<Vec<Object>> {
        self.reachable()?;
        self.inner.filter(spec).await
    }
    async fn vector_search(&self, query: VectorQuery) -> Result<Vec<ScoredId>> {
        self.reachable()?;
        self.inner.vector_search(query).await
    }
    fn semantic_search(&self) -> bool {
        self.inner.semantic_search()
    }
    async fn head_version(&self) -> Result<u64> {
        self.reachable()?;
        self.inner.head_version().await
    }
    async fn subscribe(&self, filter: SubscribeFilter) -> Result<BoxStream<'static, FeedEvent>> {
        self.inner.subscribe(filter).await
    }
}

/// A revision whose bytes are not stored yet is waited for. While the store is down, each
/// retry fails to read the theme's state; the chain goes on regardless, and once the store
/// answers and the bytes are stored, the revision serves, with no change to the state.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_retry_that_cannot_reach_the_store_schedules_another() {
    let h = started().await;
    let image = Image::new();
    let store = Arc::new(ReadsDown::new(h.store.clone()));
    let handle =
        ThemeHandle::new(ThemeRegistry::load_dir(&image.path()), THEME).expect("the theme builds");
    let live = LiveThemes::new(
        StoredThemes::new(store.clone(), h.blobs.clone()),
        handle.clone(),
    );
    // Quick retries, but enough of them that the chain does not give up on the missing
    // bytes before the store goes down, however slow the machine.
    live.set_retry_schedule(RetrySchedule {
        steps: vec![Duration::from_millis(10); 1000],
        then: Duration::from_millis(10),
    });
    live.refresh_all().await.expect("serve r1");

    let css = b"body { color: green; }\n";
    let files = files_with(&[(CSS, css)]);
    let sha = Tree::of_files(&files)
        .iter()
        .find(|(path, _)| *path == CSS)
        .map(|(_, e)| e.sha256.clone())
        .expect("the stylesheet's entry");
    commit_tree(&h, &files, &[&sha]).await;
    live.refresh(THEME).await.expect("refresh");
    let status = handle.live_status(THEME).expect("a lineage");
    assert_eq!((status.live, status.served), (1, Some(1)));
    assert!(status.waiting.is_some(), "r2 is waited for");

    // An attempt reads the state once, and with the store down stops there: more refusals
    // than one attempt makes show the chain went on after a failed attempt.
    store.set_down(true);
    wait_until("several retries fail to reach the store", || async {
        (store.refused() >= 3).then_some(())
    })
    .await;
    let status = handle.live_status(THEME).expect("a lineage");
    assert_eq!(
        (status.live, status.served),
        (1, Some(1)),
        "nothing was decided"
    );

    h.blobs
        .inner
        .put(&blob_key(&sha), css.to_vec())
        .await
        .expect("store the bytes late");
    store.set_down(false);
    let status = wait_until("r2 serves once the store answers", || async {
        handle
            .live_status(THEME)
            .filter(|s| s.live == 2 && s.served == Some(2))
    })
    .await;
    assert_eq!((status.fallback, status.waiting), (Some(1), None));
}
