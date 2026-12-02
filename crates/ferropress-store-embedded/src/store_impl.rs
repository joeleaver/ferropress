//! `impl RhypeStore for EmbeddedStore`.
//!
//! The engine verbs are synchronous and do blocking LSM I/O, so each async port
//! method offloads to `tokio::task::spawn_blocking` over a cloned `Arc<Database>`
//! (cheap; the Arc is the intended sharing handle). Each closure captures only
//! owned, `Send` values — a cloned `Arc`, owned `String` type-names, owned
//! `FieldMap`s, an owned `Vec<u64>` of ids — never `&self` or a borrow of the
//! caller's args, so the blocking work outlives this stack frame safely.
//!
//! `subscribe` is special: the engine's hub is `std::sync::mpsc` (sync), so we
//! spawn a dedicated OS thread that pumps the blocking `Receiver` into a Tokio
//! channel and hand back a `BoxStream` over that channel — the standard
//! sync->async bridge for this hub. Dropping the returned stream runs an
//! unsubscribe guard that removes the subscription from the hub; that drops the
//! hub's `Sender`, so the forwarder thread's blocking `rx.recv()` returns `Err`
//! and the thread exits deterministically — no leaked thread or hub entry, no
//! waiting on a future `publish`.

use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};

use async_trait::async_trait;
use futures_core::Stream;
use futures_core::stream::BoxStream;
use rhypedb_engine::database::Database;
use tokio_stream::wrappers::UnboundedReceiverStream;

use ferropress_core::error::{CoreError, Result as CoreResult};
use ferropress_core::query::{
    Change, Edge, FeedEvent, FilterSpec, ScoredId, SubscribeFilter, VectorQuery,
};
use ferropress_core::store::RhypeStore;
use ferropress_core::value::{FieldMap, Object, ObjectId, TypeName, Value};

use crate::{AdapterError, EmbeddedStore, convert, vectorize};

/// Flatten the two failure layers of a `spawn_blocking` over an engine verb:
/// the outer `JoinError` (task panicked / was cancelled) and the inner
/// `EngineError`. Both collapse into the appropriate `CoreError` — engine errors
/// through the adapter's precise mapping, a join failure into `CoreError::Store`
/// (an internal runtime fault, not a domain error).
fn join<T>(
    joined: Result<rhypedb_engine::error::EngineResult<T>, tokio::task::JoinError>,
) -> CoreResult<T> {
    match joined {
        Ok(engine_result) => engine_result.map_err(|e| AdapterError::from(e).into()),
        Err(join_err) => Err(CoreError::Store(format!(
            "blocking task failed: {join_err}"
        ))),
    }
}

/// Run a synchronous engine WRITE, retrying a bounded number of times on a
/// [`WriteConflict`](rhypedb_engine::error::EngineError::WriteConflict).
///
/// The engine's MVCC is first-committer-wins on overlapping keys, so two
/// concurrent foreground writes to the same object (two admin saves, a plugin
/// write racing an editor save) make the later committer fail with
/// `WriteConflict`. The `RhypeStore` write verbs are BLIND (a patch, a create, a
/// delete, an edge op — never compare-and-swap), so the port's contract is
/// last-writer-wins: the loser re-runs against the new snapshot. A conflict
/// means the commit did NOT land, so re-running is safe for every verb (a
/// conflicted create committed nothing, so a retry mints exactly one object).
/// Non-conflict errors return immediately.
///
/// (Background maintenance — rhypedb's cover-refresh worker and full-text
/// builder — no longer causes these: upstream rhypedb serializes it against
/// foreground writes with its maintenance lock since `4f1bbc4`. This retry
/// covers genuine writer-vs-writer races only.)
///
/// Runs entirely inside the caller's `spawn_blocking` thread (a short
/// `thread::sleep` backoff is a blocking sleep, which is correct here). Bounded
/// so a genuinely persistent conflict still surfaces rather than spinning forever.
fn retry_write<T>(
    mut op: impl FnMut() -> rhypedb_engine::error::EngineResult<T>,
) -> rhypedb_engine::error::EngineResult<T> {
    use rhypedb_engine::error::EngineError;
    const MAX_ATTEMPTS: u32 = 8;
    let mut attempt: u32 = 0;
    loop {
        match op() {
            Err(EngineError::WriteConflict) if attempt + 1 < MAX_ATTEMPTS => {
                attempt += 1;
                // Linear backoff to let the racing writer's commit land before
                // we re-read + re-commit. Worst case ~56ms total across 8 attempts.
                std::thread::sleep(std::time::Duration::from_millis(2 * u64::from(attempt)));
            }
            other => return other,
        }
    }
}

#[async_trait]
impl RhypeStore for EmbeddedStore {
    async fn create(&self, type_: &TypeName, fields: FieldMap) -> CoreResult<ObjectId> {
        let db = Arc::clone(self.db());
        let vectorizer = Arc::clone(self.vectorizer());
        let type_name = type_.as_str().to_owned();
        let db_fields = convert::to_db_fields(fields);
        let obj = join(
            tokio::task::spawn_blocking(move || {
                let obj = retry_write(|| db.create(&type_name, db_fields.clone()))?;
                vectorize::enqueue_written(&db, &vectorizer, &type_name, [(obj.id, &db_fields)]);
                Ok(obj)
            })
            .await,
        )?;
        Ok(ObjectId(obj.id))
    }

    async fn create_batch(
        &self,
        type_: &TypeName,
        rows: Vec<FieldMap>,
    ) -> CoreResult<Vec<ObjectId>> {
        let db = Arc::clone(self.db());
        let vectorizer = Arc::clone(self.vectorizer());
        let type_name = type_.as_str().to_owned();
        let db_rows: Vec<_> = rows.into_iter().map(convert::to_db_fields).collect();
        let objs = join(
            tokio::task::spawn_blocking(move || {
                let objs = retry_write(|| db.create_batch(&type_name, db_rows.clone()))?;
                let written = objs.iter().map(|o| o.id).zip(db_rows.iter());
                vectorize::enqueue_written(&db, &vectorizer, &type_name, written);
                Ok(objs)
            })
            .await,
        )?;
        Ok(objs.into_iter().map(|o| ObjectId(o.id)).collect())
    }

    async fn get(&self, type_: &TypeName, id: ObjectId) -> CoreResult<Object> {
        let db = Arc::clone(self.db());
        let type_name = type_.as_str().to_owned();
        let ObjectId(oid) = id;
        let obj = join(tokio::task::spawn_blocking(move || db.get(&type_name, oid)).await)?;
        Ok(convert::from_db_object(obj))
    }

    async fn get_many(&self, type_: &TypeName, ids: &[ObjectId]) -> CoreResult<Vec<Object>> {
        let db = Arc::clone(self.db());
        let type_name = type_.as_str().to_owned();
        // `get_many` borrows `&[u64]`, so materialize an owned Vec and let the
        // blocking closure lend it the slice (missing ids are silently skipped
        // by the engine; the result is sorted + deduped).
        let ids: Vec<u64> = ids.iter().map(|&ObjectId(n)| n).collect();
        let objs = join(tokio::task::spawn_blocking(move || db.get_many(&type_name, &ids)).await)?;
        Ok(objs.into_iter().map(convert::from_db_object).collect())
    }

    async fn scan(&self, type_: &TypeName) -> CoreResult<Vec<Object>> {
        let db = Arc::clone(self.db());
        let type_name = type_.as_str().to_owned();
        let objs = join(tokio::task::spawn_blocking(move || db.scan_type(&type_name)).await)?;
        Ok(objs.into_iter().map(convert::from_db_object).collect())
    }

    async fn update(&self, type_: &TypeName, id: ObjectId, patch: FieldMap) -> CoreResult<()> {
        let db = Arc::clone(self.db());
        let vectorizer = Arc::clone(self.vectorizer());
        let type_name = type_.as_str().to_owned();
        let ObjectId(oid) = id;
        let db_patch = convert::to_db_fields(patch);
        // `update` returns the merged Object; the port contract is `()`, so the
        // merged object is discarded (callers re-`get` if they need it).
        join(
            tokio::task::spawn_blocking(move || {
                retry_write(|| db.update(&type_name, oid, db_patch.clone()))?;
                vectorize::enqueue_written(&db, &vectorizer, &type_name, [(oid, &db_patch)]);
                Ok(())
            })
            .await,
        )?;
        Ok(())
    }

    async fn delete(&self, type_: &TypeName, id: ObjectId) -> CoreResult<()> {
        let db = Arc::clone(self.db());
        let type_name = type_.as_str().to_owned();
        let ObjectId(oid) = id;
        join(tokio::task::spawn_blocking(move || retry_write(|| db.delete(&type_name, oid))).await)
    }

    async fn link(&self, from: &Edge, to: ObjectId, edge_fields: FieldMap) -> CoreResult<()> {
        let db = Arc::clone(self.db());
        let source_type = from.type_name.as_str().to_owned();
        let ObjectId(source_id) = from.id;
        let field_name = from.field.clone();
        let ObjectId(target_id) = to;
        let db_edge = convert::to_db_fields(edge_fields);
        join(
            tokio::task::spawn_blocking(move || {
                retry_write(|| {
                    db.link(
                        &source_type,
                        source_id,
                        &field_name,
                        target_id,
                        Some(db_edge.clone()),
                    )
                })
            })
            .await,
        )
    }

    async fn unlink(&self, from: &Edge, to: ObjectId) -> CoreResult<()> {
        let db = Arc::clone(self.db());
        let source_type = from.type_name.as_str().to_owned();
        let ObjectId(source_id) = from.id;
        let field_name = from.field.clone();
        let ObjectId(target_id) = to;
        join(
            tokio::task::spawn_blocking(move || {
                retry_write(|| db.unlink(&source_type, source_id, &field_name, target_id))
            })
            .await,
        )
    }

    async fn get_links(&self, from: &Edge) -> CoreResult<Vec<(ObjectId, FieldMap)>> {
        let db = Arc::clone(self.db());
        let source_type = from.type_name.as_str().to_owned();
        let ObjectId(source_id) = from.id;
        let field_name = from.field.clone();
        let pairs = join(
            tokio::task::spawn_blocking(move || db.get_links(&source_type, source_id, &field_name))
                .await,
        )?;
        Ok(pairs
            .into_iter()
            .map(|(target_id, edge_fields)| {
                (ObjectId(target_id), convert::from_db_fields(edge_fields))
            })
            .collect())
    }

    async fn get_links_many(
        &self,
        type_: &TypeName,
        ids: &[ObjectId],
        field: &str,
    ) -> CoreResult<Vec<Vec<ObjectId>>> {
        let db = Arc::clone(self.db());
        let type_name = type_.as_str().to_owned();
        let field_name = field.to_owned();
        // `get_links_many` borrows `&[u64]`; materialize an owned Vec and lend it
        // the slice from inside the blocking closure.
        let source_ids: Vec<u64> = ids.iter().map(|&ObjectId(n)| n).collect();
        let groups = join(
            tokio::task::spawn_blocking(move || {
                db.get_links_many(&type_name, &source_ids, &field_name)
            })
            .await,
        )?;
        // The engine returns one group per input id (same order), each a
        // `(target_id, edge_value_bytes)` list. We only need the ids here — the
        // raw cover bytes feed the engine's own fusion path, not this port.
        Ok(groups
            .into_iter()
            .map(|pairs| pairs.into_iter().map(|(id, _bytes)| ObjectId(id)).collect())
            .collect())
    }

    async fn filter(&self, spec: FilterSpec) -> CoreResult<Vec<Object>> {
        let db = Arc::clone(self.db());
        let type_name = spec.type_name.as_str().to_owned();
        let field = spec.field;
        let op = convert::to_compare_op(spec.op);
        let limit = spec.limit;

        // Dispatch on the predicate value's variant onto the matching typed
        // `filter_scan*` fast path. Borrowed-target paths (str/bytes) move an
        // owned value into the closure and lend it. Integers widen to the i64
        // query literal the engine's integer fast path expects; f32 widens to
        // the f64 layout the float path uses. A `Null` predicate has no
        // `filter_scan` form, so it is rejected as a conversion error.
        let objs = match spec.value {
            Value::String(s) => join(
                tokio::task::spawn_blocking(move || {
                    db.filter_scan_str(&type_name, &field, op, &s, limit)
                })
                .await,
            )?,
            Value::Bool(b) => join(
                tokio::task::spawn_blocking(move || {
                    db.filter_scan_bool(&type_name, &field, op, b, limit)
                })
                .await,
            )?,
            Value::F32(n) => {
                let target = n as f64;
                join(
                    tokio::task::spawn_blocking(move || {
                        db.filter_scan_float(&type_name, &field, op, target, limit)
                    })
                    .await,
                )?
            }
            Value::F64(n) => join(
                tokio::task::spawn_blocking(move || {
                    db.filter_scan_float(&type_name, &field, op, n, limit)
                })
                .await,
            )?,
            Value::U32(n) => {
                let target = n as i64;
                join(
                    tokio::task::spawn_blocking(move || {
                        db.filter_scan(&type_name, &field, op, target, limit)
                    })
                    .await,
                )?
            }
            Value::U64(n) => {
                // The engine's integer filter path takes an `i64` target; a `u64`
                // above `i64::MAX` cannot be represented, so reject it rather than
                // wrap to a negative and return silently-wrong matches.
                let target = i64::try_from(n).map_err(|_| {
                    AdapterError::Conversion(format!(
                        "filter predicate u64 value {n} exceeds i64::MAX"
                    ))
                })?;
                join(
                    tokio::task::spawn_blocking(move || {
                        db.filter_scan(&type_name, &field, op, target, limit)
                    })
                    .await,
                )?
            }
            Value::I32(n) => {
                let target = n as i64;
                join(
                    tokio::task::spawn_blocking(move || {
                        db.filter_scan(&type_name, &field, op, target, limit)
                    })
                    .await,
                )?
            }
            Value::I64(n) => join(
                tokio::task::spawn_blocking(move || {
                    db.filter_scan(&type_name, &field, op, n, limit)
                })
                .await,
            )?,
            Value::Bytes(b) => join(
                tokio::task::spawn_blocking(move || {
                    db.filter_scan_bytes(&type_name, &field, op, &b, limit)
                })
                .await,
            )?,
            // DateTime predicates ride the engine's integer `filter_scan`: on a
            // DateTime-typed field it compares the i64 epoch-millis through the
            // ordered secondary index (range pushdown), so `created_at`/archive
            // range queries are index-served, not full scans.
            Value::DateTime(ms) => join(
                tokio::task::spawn_blocking(move || {
                    db.filter_scan(&type_name, &field, op, ms, limit)
                })
                .await,
            )?,
            Value::Json(_) => {
                return Err(AdapterError::Conversion(
                    "filter predicate value cannot be Json: JSON has no total order, so there is \
                     no filter_scan path (and a Json field cannot be @indexed)"
                        .to_owned(),
                )
                .into());
            }
            Value::Null => {
                return Err(AdapterError::Conversion(
                    "filter predicate value cannot be Null: no filter_scan path exists for a \
                     null literal"
                        .to_owned(),
                )
                .into());
            }
        };

        Ok(objs.into_iter().map(convert::from_db_object).collect())
    }

    async fn vector_search(&self, query: VectorQuery) -> CoreResult<Vec<ScoredId>> {
        let vectorizer = Arc::clone(self.vectorizer());
        let type_name = query.type_name.as_str().to_owned();
        let vector_field = query.vector_field;
        let query_text = query.query_text;
        let k = query.k;
        let ef = query.ef;
        let exact_rescore = query.exact_rescore;
        // Owned `Option<HashSet<u64>>`; `search_text` wants `Option<&HashSet<u64>>`,
        // so the closure lends it with `.as_ref()`.
        let restrict = convert::to_restrict_set(query.restrict);

        let hits = join(
            tokio::task::spawn_blocking(move || {
                vectorizer.search_text(
                    &type_name,
                    &vector_field,
                    &query_text,
                    k,
                    ef,
                    exact_rescore,
                    restrict.as_ref(),
                )
            })
            .await,
        )?;

        Ok(hits
            .into_iter()
            .map(|hit| ScoredId {
                id: ObjectId(hit.object_id),
                distance: hit.distance,
                rerank_score: hit.rerank_score,
            })
            .collect())
    }

    async fn subscribe(
        &self,
        filter: SubscribeFilter,
    ) -> CoreResult<BoxStream<'static, FeedEvent>> {
        // Register with the engine's synchronous hub. `sub_id` is the explicit
        // unsubscribe handle, used by the drop guard below for deterministic
        // teardown.
        let db_filter = convert::to_subscription_filter(filter);
        let (sub_id, rx) = self.db().subscriptions().subscribe(db_filter);

        // Bridge the blocking `std::sync::mpsc::Receiver<ChangeEvent>` onto an
        // async `tokio::sync::mpsc` channel via a dedicated OS thread (a blocking
        // `recv` must not run on a Tokio worker). The channel is unbounded: the
        // change feed has no backpressure today (a bounded channel + drop/lag
        // policy is a deliberate later choice).
        let (tx, async_rx) = tokio::sync::mpsc::unbounded_channel::<Change>();
        std::thread::Builder::new()
            .name("ferropress-sub-forward".to_owned())
            .spawn(move || {
                // Exits deterministically when EITHER the consumer drops the
                // stream (the guard unsubscribes -> the hub drops our `Sender` ->
                // `rx.recv()` returns `Err`) OR a forward `send` fails.
                while let Ok(ev) = rx.recv() {
                    if tx.send(convert::from_change_event(ev)).is_err() {
                        break;
                    }
                }
            })
            // A thread-spawn failure (OS exhaustion) is a recoverable store error,
            // never a panic on a Tokio worker.
            .map_err(|e| {
                CoreError::Store(format!(
                    "failed to spawn subscription forwarder thread: {e}"
                ))
            })?;

        // Teardown is tied to the stream's lifetime: dropping the stream runs
        // `SubscriptionStream::drop`, which unsubscribes from the hub.
        Ok(Box::pin(SubscriptionStream {
            inner: UnboundedReceiverStream::new(async_rx),
            db: Arc::clone(self.db()),
            sub_id,
        }))
    }
}

/// The change-feed stream handed to callers. Wraps the async receiver and, on
/// drop, unsubscribes from the engine hub — which removes the hub's
/// `Subscription` (dropping its `Sender`), making the forwarder thread's blocking
/// `rx.recv()` return `Err` so the thread terminates. No leaked thread or hub
/// entry, and no dependence on a future `publish`.
struct SubscriptionStream {
    inner: UnboundedReceiverStream<Change>,
    db: Arc<Database>,
    sub_id: u64,
}

impl Drop for SubscriptionStream {
    fn drop(&mut self) {
        self.db.subscriptions().unsubscribe(self.sub_id);
    }
}

impl Stream for SubscriptionStream {
    type Item = FeedEvent;

    fn poll_next(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        // `inner` is `Unpin` (so is the whole struct), so we can project safely.
        // The in-process feed is lossless, so every item is a `Change` (this
        // adapter never yields `FeedEvent::Resync`).
        Pin::new(&mut self.get_mut().inner)
            .poll_next(cx)
            .map(|item| item.map(FeedEvent::Change))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use ferropress_core::query::Edge;
    use ferropress_core::store::RhypeStore;
    use ferropress_core::value::{FieldMap, ObjectId, TypeName, Value};
    use ferropress_core::{POST_TYPE, TAXONOMY_TYPE, TERM_TYPE};

    use crate::EmbeddedStore;

    fn edge(type_name: &str, id: ObjectId, field: &str) -> Edge {
        Edge {
            type_name: TypeName::from(type_name),
            id,
            field: field.to_owned(),
        }
    }

    async fn seed_post(store: &EmbeddedStore, slug: &str) -> ObjectId {
        let mut fields: FieldMap = FieldMap::new();
        fields.insert("slug".to_owned(), Value::String(slug.to_owned()));
        fields.insert("title".to_owned(), Value::String(slug.to_owned()));
        fields.insert("post_type".to_owned(), Value::String("post".to_owned()));
        fields.insert("status".to_owned(), Value::String("published".to_owned()));
        RhypeStore::create(store, &TypeName::from(POST_TYPE), fields)
            .await
            .expect("seed post")
    }

    async fn seed_term(store: &EmbeddedStore, slug: &str) -> ObjectId {
        let mut fields: FieldMap = FieldMap::new();
        fields.insert("slug".to_owned(), Value::String(slug.to_owned()));
        fields.insert("name".to_owned(), Value::String(slug.to_owned()));
        RhypeStore::create(store, &TypeName::from(TERM_TYPE), fields)
            .await
            .expect("seed term")
    }

    /// The taxonomy archive backbone: `Term.objects @inverse(Post.terms)` — a TO-MANY
    /// M:N inverse (every other inverse in the schema targets a to-one field) — must
    /// traverse from the Term side via the plain `get_links` verb, with NO backfill
    /// step: the reverse edge is written by `link()` itself, so linking Post→Term is
    /// alone sufficient for Term→Post to resolve.
    #[tokio::test]
    async fn term_objects_inverse_traverses_post_terms_both_ways() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let store = Arc::new(EmbeddedStore::open(tmp.path().join("db")).expect("open"));

        let post_a = seed_post(&store, "a-post").await;
        let post_b = seed_post(&store, "b-post").await;
        let term = seed_term(&store, "space-opera").await;

        // Forward links: both posts carry the term.
        for post in [post_a, post_b] {
            store
                .link(&edge(POST_TYPE, post, "terms"), term, FieldMap::new())
                .await
                .expect("link post->term");
        }

        // Inverse traversal from the TERM side returns both posts (ids only; the
        // edge FieldMap on an inverse read carries source-object internals we
        // deliberately ignore — consume IDS ONLY, per the design note).
        let via_inverse: Vec<ObjectId> = store
            .get_links(&edge(TERM_TYPE, term, "objects"))
            .await
            .expect("get_links Term.objects")
            .into_iter()
            .map(|(id, _)| id)
            .collect();
        assert!(via_inverse.contains(&post_a), "post_a via inverse");
        assert!(via_inverse.contains(&post_b), "post_b via inverse");
        assert_eq!(via_inverse.len(), 2);

        // The batched id-only fast path works on the inverse too (the archive
        // rollup query's shape).
        let batched = store
            .get_links_many(&TypeName::from(TERM_TYPE), &[term], "objects")
            .await
            .expect("get_links_many Term.objects");
        assert_eq!(batched.len(), 1);
        assert_eq!(batched[0].len(), 2);

        // Unlinking the forward edge retires the inverse: membership REMOVAL is
        // visible from the Term side (though eventless — the serve layer's blunt
        // evict covers that; this asserts the DATA is right).
        store
            .unlink(&edge(POST_TYPE, post_a, "terms"), term)
            .await
            .expect("unlink");
        let after: Vec<ObjectId> = store
            .get_links(&edge(TERM_TYPE, term, "objects"))
            .await
            .expect("get_links after unlink")
            .into_iter()
            .map(|(id, _)| id)
            .collect();
        assert_eq!(after, vec![post_b], "unlinked post gone from the inverse");

        // The forward direction still resolves for the surviving link.
        let forward: Vec<ObjectId> = store
            .get_links(&edge(POST_TYPE, post_b, "terms"))
            .await
            .expect("forward get_links")
            .into_iter()
            .map(|(id, _)| id)
            .collect();
        assert_eq!(forward, vec![term]);
    }

    /// `Term.parent @on_delete(remove)`: deleting a parent term PROMOTES its
    /// children to roots (the parent link is removed) — it does NOT cascade-delete
    /// them. The admin term-delete handler's contract depends on exactly this.
    /// `Term.taxonomy @on_delete(cascade)` is the opposite: deleting a Taxonomy
    /// deletes its terms.
    #[tokio::test]
    async fn deleting_a_parent_term_promotes_children_and_taxonomy_delete_cascades() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let store = Arc::new(EmbeddedStore::open(tmp.path().join("db")).expect("open"));

        let parent = seed_term(&store, "parent").await;
        let child = seed_term(&store, "child").await;
        store
            .link(&edge(TERM_TYPE, child, "parent"), parent, FieldMap::new())
            .await
            .expect("link child->parent");

        store
            .delete(&TypeName::from(TERM_TYPE), parent)
            .await
            .expect("delete parent");

        // The child SURVIVES, promoted to a root (no parent link).
        let obj = store
            .get(&TypeName::from(TERM_TYPE), child)
            .await
            .expect("child survives its parent's deletion");
        assert_eq!(obj.id, child);
        let parents = store
            .get_links(&edge(TERM_TYPE, child, "parent"))
            .await
            .expect("get_links parent");
        assert!(parents.is_empty(), "child promoted to root");

        // Taxonomy delete CASCADES to its terms.
        let mut tax_fields: FieldMap = FieldMap::new();
        tax_fields.insert("key".to_owned(), Value::String("category".to_owned()));
        tax_fields.insert("label".to_owned(), Value::String("Categories".to_owned()));
        tax_fields.insert("hierarchical".to_owned(), Value::Bool(true));
        tax_fields.insert("multiple".to_owned(), Value::Bool(true));
        let tax = store
            .create(&TypeName::from(TAXONOMY_TYPE), tax_fields)
            .await
            .expect("create taxonomy");
        store
            .link(&edge(TERM_TYPE, child, "taxonomy"), tax, FieldMap::new())
            .await
            .expect("link term->taxonomy");
        store
            .delete(&TypeName::from(TAXONOMY_TYPE), tax)
            .await
            .expect("delete taxonomy");
        assert!(
            store.get(&TypeName::from(TERM_TYPE), child).await.is_err(),
            "taxonomy delete cascades to its terms"
        );
    }
}
