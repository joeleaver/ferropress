//! A cancel that comes as the import writes its last entry, when no entry is to be
//! written again for its links, leaves nothing of the entries out: the run is
//! reported as cancelled in the step after them, which it left unreached.

use std::sync::atomic::{AtomicUsize, Ordering};

use async_trait::async_trait;
use futures_core::stream::BoxStream;

use ferropress_core::IMPORT_RECORD_TYPE;
use ferropress_core::error::Result as CoreResult;
use ferropress_core::query::{FeedEvent, FilterSpec, ScoredId, SubscribeFilter, VectorQuery};
use ferropress_core::txn::{Transaction, TxnCommitted};
use ferropress_core::value::Object;

use super::import_apply::{apply, sample, site_over, tally};
use super::*;
use crate::import::{Options, Stop};

/// The embedded store, asking an import to stop as the record of its `last`-th
/// post or page is written: the moment that entry has been written in full.
struct StopAtEntry {
    inner: Arc<dyn RhypeStore>,
    stop: Arc<Stop>,
    last: usize,
    entries: AtomicUsize,
}

#[async_trait]
impl RhypeStore for StopAtEntry {
    async fn create(&self, t: &TypeName, f: FieldMap) -> CoreResult<ObjectId> {
        let entry = t.as_str() == IMPORT_RECORD_TYPE
            && matches!(f.get("kind"), Some(Value::String(k)) if k == "post" || k == "page");
        let id = self.inner.create(t, f).await?;
        if entry && self.entries.fetch_add(1, Ordering::SeqCst) + 1 == self.last {
            self.stop.request("jane");
        }
        Ok(id)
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
    async fn link(&self, from: &Edge, to: ObjectId, fields: FieldMap) -> CoreResult<()> {
        self.inner.link(from, to, fields).await
    }
    async fn unlink(&self, from: &Edge, to: ObjectId) -> CoreResult<()> {
        self.inner.unlink(from, to).await
    }
    async fn get_links(&self, from: &Edge) -> CoreResult<Vec<(ObjectId, FieldMap)>> {
        self.inner.get_links(from).await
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
    async fn subscribe(&self, f: SubscribeFilter) -> CoreResult<BoxStream<'static, FeedEvent>> {
        self.inner.subscribe(f).await
    }
}

#[tokio::test]
async fn a_stop_as_the_last_entry_is_written_names_the_step_after_the_entries() {
    // The sample's entries, as an import of it writes them.
    let entries = {
        let dir = tempfile::tempdir().unwrap();
        let (_, state, who) = site_over(dir.path(), |s| s).await;
        let o = apply(&state, &who, &sample(), &Options::default()).await;
        tally(&o, "post").created + tally(&o, "page").created
    };
    assert!(entries > 1, "the sample has several entries");

    let dir = tempfile::tempdir().unwrap();
    let stop = Arc::new(Stop::default());
    let (_, state, who) = site_over(dir.path(), |inner| {
        Arc::new(StopAtEntry {
            inner,
            stop: Arc::clone(&stop),
            last: entries,
            entries: AtomicUsize::new(0),
        })
    })
    .await;
    let o = apply(
        &state,
        &who,
        &sample(),
        &Options {
            stop: Some(Arc::clone(&stop)),
            ..Options::default()
        },
    )
    .await;
    // Every entry was written and counted; the comments were left unreached.
    assert_eq!(o.stopped_in, Some("comments"), "{}", o.render_tally());
    assert_eq!(
        tally(&o, "post").created + tally(&o, "page").created,
        entries,
        "{}",
        o.render_tally()
    );
    assert_eq!(tally(&o, "comment"), crate::import::Tally::default());
    let said: Vec<&str> = o
        .report
        .findings
        .iter()
        .filter(|f| f.code == "import_cancelled")
        .map(|f| f.message.as_str())
        .collect();
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(said[0].contains("comments step"), "{}", said[0]);
}
