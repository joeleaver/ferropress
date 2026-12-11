//! A store that can hold the service's next transaction until the test says go, so a
//! competing write lands deterministically between the service's read and its commit:
//! the window every guard in the service exists for.

use std::sync::Arc;

use async_trait::async_trait;
use ferropress_core::error::{CoreError, Result};
use ferropress_core::query::{Edge, FeedEvent, FilterSpec, ScoredId, SubscribeFilter, VectorQuery};
use ferropress_core::store::RhypeStore;
use ferropress_core::txn::{Transaction, TxnCommitted};
use ferropress_core::value::{FieldMap, Object, ObjectId, TypeName};
use futures_core::stream::BoxStream;
use parking_lot::Mutex;
use tokio::sync::oneshot;

/// Forwards everything to `inner`; `transaction` first waits out a pending hold.
pub(crate) struct Interposer {
    inner: Arc<dyn RhypeStore>,
    hold: Mutex<Option<Hold>>,
}

/// The store's end of a hold.
struct Hold {
    /// Transactions to let through before holding one.
    skip: usize,
    reached: oneshot::Sender<()>,
    /// `true` to run the held transaction, `false` to fail it.
    resume: oneshot::Receiver<bool>,
}

/// The test's end of a hold: wait until the service reaches its commit, write, then
/// let it go.
pub(crate) struct Held {
    reached: oneshot::Receiver<()>,
    resume: oneshot::Sender<bool>,
}

impl Interposer {
    pub(crate) fn new(inner: Arc<dyn RhypeStore>) -> Self {
        Self {
            inner,
            hold: Mutex::new(None),
        }
    }

    /// Hold the next transaction (only the next one) until [`Held::resume`].
    pub(crate) fn hold_next_transaction(&self) -> Held {
        self.hold_transaction_after(0)
    }

    /// Let `skip` transactions through, then hold the next one.
    pub(crate) fn hold_transaction_after(&self, skip: usize) -> Held {
        let (reached_tx, reached) = oneshot::channel();
        let (resume, resume_rx) = oneshot::channel();
        *self.hold.lock() = Some(Hold {
            skip,
            reached: reached_tx,
            resume: resume_rx,
        });
        Held { reached, resume }
    }
}

impl Held {
    /// Wait until the service has done its reads and asked to commit.
    pub(crate) async fn reached(&mut self) {
        (&mut self.reached)
            .await
            .expect("the service never reached a transaction");
    }

    /// Let the held transaction run.
    pub(crate) fn resume(self) {
        self.resume
            .send(true)
            .expect("the held transaction went away");
    }

    /// Fail the held transaction without running it, as a connection lost before the
    /// commit would.
    pub(crate) fn fail(self) {
        self.resume
            .send(false)
            .expect("the held transaction went away");
    }
}

#[async_trait]
impl RhypeStore for Interposer {
    async fn create(&self, type_: &TypeName, fields: FieldMap) -> Result<ObjectId> {
        self.inner.create(type_, fields).await
    }
    async fn create_batch(&self, type_: &TypeName, rows: Vec<FieldMap>) -> Result<Vec<ObjectId>> {
        self.inner.create_batch(type_, rows).await
    }
    async fn transaction(&self, txn: Transaction) -> Result<TxnCommitted> {
        let hold = {
            let mut pending = self.hold.lock();
            match pending.as_mut() {
                Some(hold) if hold.skip > 0 => {
                    hold.skip -= 1;
                    None
                }
                _ => pending.take(),
            }
        };
        if let Some(Hold {
            reached, resume, ..
        }) = hold
        {
            reached.send(()).expect("the test stopped waiting");
            if !resume
                .await
                .expect("the test never resumed the transaction")
            {
                return Err(CoreError::Unavailable(
                    "the test failed this transaction".into(),
                ));
            }
        }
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
    async fn get_links_many(
        &self,
        type_: &TypeName,
        ids: &[ObjectId],
        field: &str,
    ) -> Result<Vec<Vec<ObjectId>>> {
        self.inner.get_links_many(type_, ids, field).await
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
