//! A counting [`RhypeStore`] wrapper for tests that assert how a path touches the store.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use async_trait::async_trait;
use ferropress_core::Object;
use ferropress_core::error::Result as CoreResult;
use ferropress_core::query::{Edge, FeedEvent, FilterSpec, ScoredId, SubscribeFilter, VectorQuery};
use ferropress_core::store::RhypeStore;
use ferropress_core::txn::{Transaction, TxnCommitted};
use ferropress_core::value::{FieldMap, ObjectId, TypeName};
use futures_core::stream::BoxStream;

/// A store wrapper that counts every write, every whole-type `scan` (an indexed `filter`
/// lookup is not counted), and every read by id (`get`, `get_many`, `get_links`,
/// `get_links_many`). The theme gate must make no write; an empty date archive must load no
/// posts; a page of search results makes a fixed number of reads by id.
pub(super) struct CountingStore {
    pub(super) inner: Arc<dyn RhypeStore>,
    pub(super) writes: AtomicUsize,
    pub(super) scans: AtomicUsize,
    pub(super) id_reads: AtomicUsize,
}

impl CountingStore {
    fn wrote(&self) {
        self.writes.fetch_add(1, Ordering::SeqCst);
    }

    fn read(&self) {
        self.scans.fetch_add(1, Ordering::SeqCst);
    }
    fn read_by_id(&self) {
        self.id_reads.fetch_add(1, Ordering::SeqCst);
    }
}

#[async_trait]
impl RhypeStore for CountingStore {
    async fn create(&self, type_: &TypeName, fields: FieldMap) -> CoreResult<ObjectId> {
        self.wrote();
        self.inner.create(type_, fields).await
    }
    async fn create_batch(
        &self,
        type_: &TypeName,
        rows: Vec<FieldMap>,
    ) -> CoreResult<Vec<ObjectId>> {
        self.wrote();
        self.inner.create_batch(type_, rows).await
    }
    async fn transaction(&self, txn: Transaction) -> CoreResult<TxnCommitted> {
        self.wrote();
        self.inner.transaction(txn).await
    }
    async fn get(&self, type_: &TypeName, id: ObjectId) -> CoreResult<Object> {
        self.read_by_id();
        self.inner.get(type_, id).await
    }
    async fn get_many(&self, type_: &TypeName, ids: &[ObjectId]) -> CoreResult<Vec<Object>> {
        self.read_by_id();
        self.inner.get_many(type_, ids).await
    }
    async fn scan(&self, type_: &TypeName) -> CoreResult<Vec<Object>> {
        self.read();
        self.inner.scan(type_).await
    }
    async fn update(&self, type_: &TypeName, id: ObjectId, patch: FieldMap) -> CoreResult<()> {
        self.wrote();
        self.inner.update(type_, id, patch).await
    }
    async fn delete(&self, type_: &TypeName, id: ObjectId) -> CoreResult<()> {
        self.wrote();
        self.inner.delete(type_, id).await
    }
    async fn link(&self, from: &Edge, to: ObjectId, edge_fields: FieldMap) -> CoreResult<()> {
        self.wrote();
        self.inner.link(from, to, edge_fields).await
    }
    async fn unlink(&self, from: &Edge, to: ObjectId) -> CoreResult<()> {
        self.wrote();
        self.inner.unlink(from, to).await
    }
    async fn get_links(&self, from: &Edge) -> CoreResult<Vec<(ObjectId, FieldMap)>> {
        self.read_by_id();
        self.inner.get_links(from).await
    }
    async fn get_links_many(
        &self,
        type_: &TypeName,
        ids: &[ObjectId],
        field: &str,
    ) -> CoreResult<Vec<Vec<ObjectId>>> {
        self.read_by_id();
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
    async fn head_version(&self) -> ferropress_core::error::Result<u64> {
        self.inner.head_version().await
    }
    async fn subscribe(
        &self,
        filter: SubscribeFilter,
    ) -> CoreResult<BoxStream<'static, FeedEvent>> {
        self.inner.subscribe(filter).await
    }
}
