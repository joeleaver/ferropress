//! A store that runs another writer's write at one chosen point of a request, so a race
//! the code must survive is played deterministically rather than hoped for: the write
//! lands exactly between the request's reads and its own write.

use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use async_trait::async_trait;
use futures_core::future::BoxFuture;
use futures_core::stream::BoxStream;

use ferropress_core::error::Result as CoreResult;
use ferropress_core::query::{Edge, FeedEvent, FilterSpec, ScoredId, SubscribeFilter, VectorQuery};
use ferropress_core::store::RhypeStore;
use ferropress_core::txn::{Transaction, TxnCommitted};
use ferropress_core::value::{FieldMap, Object, ObjectId, TypeName};

use std::sync::Arc;

/// Another writer's write, run once, through the real store.
pub(crate) type Interloper = Box<dyn FnOnce() -> BoxFuture<'static, ()> + Send>;

/// Where [`RacingStore`] runs its [`Interloper`]: just before the first call of that kind
/// that passes through it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Trigger {
    /// A transaction.
    Transaction,
    /// A delete of an object of this type.
    Delete(&'static str),
    /// A link of this relation field.
    Link(&'static str),
}

/// The real store, running an [`Interloper`] at its [`Trigger`], and counting the
/// transactions.
pub(crate) struct RacingStore {
    inner: Arc<dyn RhypeStore>,
    trigger: Trigger,
    interloper: Mutex<Option<Interloper>>,
    pub(crate) transactions: AtomicUsize,
}

impl RacingStore {
    pub(crate) fn new(
        inner: Arc<dyn RhypeStore>,
        trigger: Trigger,
        interloper: Interloper,
    ) -> Self {
        Self {
            inner,
            trigger,
            interloper: Mutex::new(Some(interloper)),
            transactions: AtomicUsize::new(0),
        }
    }

    /// Run the interloper if `at` is its trigger and it has not run yet.
    async fn at(&self, at: Trigger) {
        if at != self.trigger {
            return;
        }
        let interloper = self.interloper.lock().unwrap().take();
        if let Some(interloper) = interloper {
            interloper().await;
        }
    }

    /// Whether the interloper has run.
    pub(crate) fn fired(&self) -> bool {
        self.interloper.lock().unwrap().is_none()
    }
}

#[async_trait]
impl RhypeStore for RacingStore {
    async fn create(&self, type_: &TypeName, fields: FieldMap) -> CoreResult<ObjectId> {
        self.inner.create(type_, fields).await
    }
    async fn create_batch(
        &self,
        type_: &TypeName,
        rows: Vec<FieldMap>,
    ) -> CoreResult<Vec<ObjectId>> {
        self.inner.create_batch(type_, rows).await
    }
    async fn transaction(&self, txn: Transaction) -> CoreResult<TxnCommitted> {
        self.transactions.fetch_add(1, Ordering::SeqCst);
        self.at(Trigger::Transaction).await;
        self.inner.transaction(txn).await
    }
    async fn get(&self, type_: &TypeName, id: ObjectId) -> CoreResult<Object> {
        self.inner.get(type_, id).await
    }
    async fn get_many(&self, type_: &TypeName, ids: &[ObjectId]) -> CoreResult<Vec<Object>> {
        self.inner.get_many(type_, ids).await
    }
    async fn scan(&self, type_: &TypeName) -> CoreResult<Vec<Object>> {
        self.inner.scan(type_).await
    }
    async fn update(&self, type_: &TypeName, id: ObjectId, patch: FieldMap) -> CoreResult<()> {
        self.inner.update(type_, id, patch).await
    }
    async fn delete(&self, type_: &TypeName, id: ObjectId) -> CoreResult<()> {
        if let Trigger::Delete(t) = self.trigger
            && type_.as_str() == t
        {
            self.at(self.trigger).await;
        }
        self.inner.delete(type_, id).await
    }
    async fn link(&self, from: &Edge, to: ObjectId, edge_fields: FieldMap) -> CoreResult<()> {
        if let Trigger::Link(field) = self.trigger
            && from.field == field
        {
            self.at(self.trigger).await;
        }
        self.inner.link(from, to, edge_fields).await
    }
    async fn unlink(&self, from: &Edge, to: ObjectId) -> CoreResult<()> {
        self.inner.unlink(from, to).await
    }
    async fn get_links(&self, from: &Edge) -> CoreResult<Vec<(ObjectId, FieldMap)>> {
        self.inner.get_links(from).await
    }
    async fn get_links_many(
        &self,
        type_: &TypeName,
        ids: &[ObjectId],
        field: &str,
    ) -> CoreResult<Vec<Vec<ObjectId>>> {
        self.inner.get_links_many(type_, ids, field).await
    }
    async fn filter(&self, spec: FilterSpec) -> CoreResult<Vec<Object>> {
        self.inner.filter(spec).await
    }
    async fn vector_search(&self, query: VectorQuery) -> CoreResult<Vec<ScoredId>> {
        self.inner.vector_search(query).await
    }
    fn semantic_search(&self) -> bool {
        self.inner.semantic_search()
    }
    async fn head_version(&self) -> CoreResult<u64> {
        self.inner.head_version().await
    }
    async fn subscribe(
        &self,
        filter: SubscribeFilter,
    ) -> CoreResult<BoxStream<'static, FeedEvent>> {
        self.inner.subscribe(filter).await
    }
}
