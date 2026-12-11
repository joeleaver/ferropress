//! `reconcile_to_one`, the idiom behind every admin to-one link (a post's or page's
//! `featured_media`, a page's `parent`, a menu item's `parent`), unit-tested against the real
//! embedded store: after it the relation holds exactly the target, the old target is
//! explicitly unlinked (the port does not promise that linking a to-one field replaces its
//! old link, even though the embedded store does), and a no-op reconcile writes nothing.

use std::sync::atomic::{AtomicUsize, Ordering};

use async_trait::async_trait;
use futures_core::stream::BoxStream;

use ferropress_core::error::Result as CoreResult;
use ferropress_core::query::{FeedEvent, FilterSpec, ScoredId, SubscribeFilter, VectorQuery};
use ferropress_core::txn::{Transaction, TxnCommitted};
use ferropress_core::value::Object;

use super::*;
use crate::admin::reconcile_to_one;

/// The embedded store, counting the link writes that pass through it.
struct CountingStore {
    inner: Arc<dyn RhypeStore>,
    links: AtomicUsize,
    unlinks: AtomicUsize,
}

impl CountingStore {
    fn writes(&self) -> (usize, usize) {
        (
            self.links.load(Ordering::SeqCst),
            self.unlinks.load(Ordering::SeqCst),
        )
    }
}

#[async_trait]
impl RhypeStore for CountingStore {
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
        self.links.fetch_add(1, Ordering::SeqCst);
        self.inner.link(from, to, fields).await
    }
    async fn unlink(&self, from: &Edge, to: ObjectId) -> CoreResult<()> {
        self.unlinks.fetch_add(1, Ordering::SeqCst);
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
    async fn head_version(&self) -> ferropress_core::error::Result<u64> {
        self.inner.head_version().await
    }
    async fn subscribe(&self, f: SubscribeFilter) -> CoreResult<BoxStream<'static, FeedEvent>> {
        self.inner.subscribe(f).await
    }
}

/// A post, three media rows to point its `featured_media` at, and the counting store.
async fn fixture(dir: &Path) -> (Arc<CountingStore>, Edge, [ObjectId; 3]) {
    let (inner, _state) = boot(dir);
    let post = seed_post(&inner, "post", Status::Draft).await;
    let media = [
        seed_media(&inner, "aaaa-0001").await,
        seed_media(&inner, "aaaa-0002").await,
        seed_media(&inner, "aaaa-0003").await,
    ];
    let edge = Edge {
        type_name: TypeName::from(POST_TYPE),
        id: post,
        field: "featured_media".to_owned(),
    };
    let store = Arc::new(CountingStore {
        inner,
        links: AtomicUsize::new(0),
        unlinks: AtomicUsize::new(0),
    });
    (store, edge, media)
}

/// The relation's current targets, sorted.
async fn targets(store: &Arc<CountingStore>, edge: &Edge) -> Vec<ObjectId> {
    let mut ids: Vec<ObjectId> = store
        .get_links(edge)
        .await
        .expect("get links")
        .into_iter()
        .map(|(id, _)| id)
        .collect();
    ids.sort();
    ids
}

#[tokio::test]
async fn reconcile_to_one_leaves_exactly_the_target_and_writes_nothing_on_a_no_op() {
    let tmp = tempfile::tempdir().unwrap();
    let (counting, edge, [a, b, _]) = fixture(tmp.path()).await;
    let store: Arc<dyn RhypeStore> = counting.clone();
    let reconcile = |target| {
        let (store, edge) = (Arc::clone(&store), edge.clone());
        async move {
            reconcile_to_one(&store, &edge, target)
                .await
                .expect("reconcile")
        }
    };

    // Empty -> A.
    reconcile(Some(a)).await;
    assert_eq!(targets(&counting, &edge).await, vec![a]);
    assert_eq!(counting.writes(), (1, 0));

    // A -> A: nothing to do, so nothing is written (no unlink/relink churn on the feed).
    reconcile(Some(a)).await;
    assert_eq!(targets(&counting, &edge).await, vec![a]);
    assert_eq!(
        counting.writes(),
        (1, 0),
        "a no-op reconcile writes nothing"
    );

    // A -> B: the old link is gone, not merely joined by the new one.
    reconcile(Some(b)).await;
    assert_eq!(targets(&counting, &edge).await, vec![b]);
    assert_eq!(counting.writes(), (2, 1), "B linked, then A unlinked");

    // B -> none clears the relation.
    reconcile(None).await;
    assert_eq!(targets(&counting, &edge).await, Vec::<ObjectId>::new());
    assert_eq!(counting.writes(), (2, 2), "B unlinked");
    // And clearing an empty relation writes nothing.
    let before = counting.writes();
    reconcile(None).await;
    assert_eq!(counting.writes(), before);
}
