//! A retiring delete that happened is reported as done, even when removing the older fence
//! rows afterwards fails (`ferropress_core::id_fence`): the fence holds either way, and the
//! rows left over are removed by the next call. Reporting it as failed would make a caller
//! skip what follows the delete (media's bytes) and answer an error for a delete that
//! happened.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use async_trait::async_trait;
use futures_util::stream::BoxStream;

use ferropress_core::error::{CoreError, Result};
use ferropress_core::id_fence::{delete_all_retiring_ids, delete_retiring_id};
use ferropress_core::query::{Edge, FeedEvent, FilterSpec, ScoredId, SubscribeFilter, VectorQuery};
use ferropress_core::store::RhypeStore;
use ferropress_core::txn::{Transaction, TxnCommitted};
use ferropress_core::value::{FieldMap, Object, ObjectId, TypeName, Value};
use ferropress_core::{ID_FENCE_TYPE, POST_TYPE};
use ferropress_store_embedded::EmbeddedStore;

/// The embedded store, except that deleting a fence row fails while `fail` is set.
struct FenceDeletesFail {
    inner: Arc<dyn RhypeStore>,
    fail: AtomicBool,
}

#[async_trait]
impl RhypeStore for FenceDeletesFail {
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
        self.inner.get(type_, id).await
    }
    async fn get_many(&self, type_: &TypeName, ids: &[ObjectId]) -> Result<Vec<Object>> {
        self.inner.get_many(type_, ids).await
    }
    async fn scan(&self, type_: &TypeName) -> Result<Vec<Object>> {
        self.inner.scan(type_).await
    }
    async fn update(&self, type_: &TypeName, id: ObjectId, patch: FieldMap) -> Result<()> {
        self.inner.update(type_, id, patch).await
    }
    async fn delete(&self, type_: &TypeName, id: ObjectId) -> Result<()> {
        if type_.as_str() == ID_FENCE_TYPE && self.fail.load(Ordering::SeqCst) {
            return Err(CoreError::Store("injected: the fence row stays".to_owned()));
        }
        self.inner.delete(type_, id).await
    }
    async fn link(&self, from: &Edge, to: ObjectId, edge_fields: FieldMap) -> Result<()> {
        self.inner.link(from, to, edge_fields).await
    }
    async fn unlink(&self, from: &Edge, to: ObjectId) -> Result<()> {
        self.inner.unlink(from, to).await
    }
    async fn get_links(&self, from: &Edge) -> Result<Vec<(ObjectId, FieldMap)>> {
        self.inner.get_links(from).await
    }
    async fn filter(&self, spec: FilterSpec) -> Result<Vec<Object>> {
        self.inner.filter(spec).await
    }
    async fn vector_search(&self, query: VectorQuery) -> Result<Vec<ScoredId>> {
        self.inner.vector_search(query).await
    }
    fn semantic_search(&self) -> bool {
        self.inner.semantic_search()
    }
    async fn head_version(&self) -> ferropress_core::error::Result<u64> {
        self.inner.head_version().await
    }
    async fn subscribe(&self, filter: SubscribeFilter) -> Result<BoxStream<'static, FeedEvent>> {
        self.inner.subscribe(filter).await
    }
}

async fn post(store: &dyn RhypeStore, slug: &str) -> ObjectId {
    let fields = FieldMap::from([("slug".to_owned(), Value::String(slug.to_owned()))]);
    store
        .create(&TypeName::from(POST_TYPE), fields)
        .await
        .expect("create post")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_delete_that_happened_is_done_even_if_old_fences_stay() {
    let store = FenceDeletesFail {
        inner: Arc::new(EmbeddedStore::open_in_memory().expect("open")),
        fail: AtomicBool::new(false),
    };
    let posts = TypeName::from(POST_TYPE);
    let fences = TypeName::from(ID_FENCE_TYPE);
    let first = post(&store, "first").await;
    delete_retiring_id(&store, &posts, first)
        .await
        .expect("the first fence goes up");

    store.fail.store(true, Ordering::SeqCst);
    let second = post(&store, "second").await;
    delete_retiring_id(&store, &posts, second)
        .await
        .expect("the delete happened, so it is done");
    let (third, fourth) = (post(&store, "third").await, post(&store, "fourth").await);
    delete_all_retiring_ids(&store, &posts, &[third, fourth])
        .await
        .expect("the batch was deleted, so it is done");
    for id in [second, third, fourth] {
        assert!(matches!(
            store.get(&posts, id).await,
            Err(CoreError::NotFound { .. })
        ));
    }
    let left = store.scan(&fences).await.expect("scan fences");
    assert_eq!(left.len(), 3, "the old fence rows stayed: {left:?}");

    store.fail.store(false, Ordering::SeqCst);
    let fifth = post(&store, "fifth").await;
    delete_retiring_id(&store, &posts, fifth)
        .await
        .expect("retire");
    let left = store.scan(&fences).await.expect("scan fences");
    assert_eq!(left.len(), 1, "the next delete removed them: {left:?}");
    assert!(left[0].id.0 > fifth.0);
}
