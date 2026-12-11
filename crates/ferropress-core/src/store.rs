//! The `RhypeStore` PORT — the central abstraction over the typed object store.
//!
//! This trait is *async* even though rhypedb's engine verbs are all synchronous:
//! the engine does blocking LSM I/O, so the embedded adapter wraps each call in
//! `tokio::task::spawn_blocking` and bridges the synchronous change-subscription
//! `mpsc::Receiver` into an async `Stream`. Making the port async is what lets
//! the HTTP/serve layers stay non-blocking and lets a future networked adapter
//! drop in without changing call sites.
//!
//! INVARIANT: every type in this signature is a `ferropress-core` type. No
//! rhypedb type appears here — that is the whole point of the port. The verbs
//! mirror, one-to-one where it matters, the engine surface we verified in
//! `rhypedb-engine::database`: create/create_batch/get/get_many/update/delete,
//! the guarded write transaction (`write_txn`, → `transaction`),
//! link/unlink/get_links, filter_scan* (→ `filter`), the vectorizer search
//! (→ `vector_search`), and the subscription hub (→ `subscribe`).

use async_trait::async_trait;
use futures_core::stream::BoxStream;

use crate::error::Result;
use crate::query::{Edge, FeedEvent, FilterSpec, ScoredId, SubscribeFilter, VectorQuery};
use crate::txn::{Transaction, TxnCommitted};
use crate::value::{FieldMap, Object, ObjectId, TypeName};

/// A typed object store with relationships, semantic search, and a change feed.
///
/// Implementors: `ferropress-store-embedded::EmbeddedStore` (over the embedded
/// rhypedb engine) and `ferropress-store-remote::RemoteStore` (over a
/// rhypedb-server). `ferropress-store-conformance` holds both to one contract.
/// The trait is object-safe so the server can
/// hold an `Arc<dyn RhypeStore>` and inject it everywhere.
#[async_trait]
pub trait RhypeStore: Send + Sync + 'static {
    /// Create one object; returns its new id. `fields` must satisfy the schema
    /// for `type_`.
    async fn create(&self, type_: &TypeName, fields: FieldMap) -> Result<ObjectId>;

    /// Create many objects in one engine batch.
    async fn create_batch(&self, type_: &TypeName, rows: Vec<FieldMap>) -> Result<Vec<ObjectId>>;

    /// Commit several creates, updates and deletes as one, with guards: all of
    /// them or none (see [`crate::txn`] for the full contract). A guard that
    /// does not hold, or a `@unique` value already taken, fails it with
    /// [`CoreError::Conflict`](crate::CoreError::Conflict); any other failed
    /// operation fails it with that operation's error. Either way nothing is
    /// written, except that an `Unavailable` whose outcome the store cannot
    /// know (a connection lost after sending) may have committed in full: re-read
    /// after it. An empty transaction writes nothing and succeeds.
    ///
    /// There is deliberately no default implementation: an adapter that cannot
    /// commit atomically must not pretend to by running the operations one by
    /// one.
    async fn transaction(&self, txn: Transaction) -> Result<TxnCommitted>;

    /// Read one object by id. Errors `NotFound` if absent.
    async fn get(&self, type_: &TypeName, id: ObjectId) -> Result<Object>;

    /// Read many objects; missing ids are skipped (mirrors `get_many`).
    async fn get_many(&self, type_: &TypeName, ids: &[ObjectId]) -> Result<Vec<Object>>;

    /// Full type scan (use sparingly; prefer `filter`).
    async fn scan(&self, type_: &TypeName) -> Result<Vec<Object>>;

    /// Patch a subset of an object's fields.
    async fn update(&self, type_: &TypeName, id: ObjectId, patch: FieldMap) -> Result<()>;

    /// Delete an object; the engine enforces declared `@on_delete` policies.
    async fn delete(&self, type_: &TypeName, id: ObjectId) -> Result<()>;

    /// Add a relation edge from `from` to `to`, with optional edge fields
    /// (validated against the relation's declared edge scalar types).
    async fn link(&self, from: &Edge, to: ObjectId, edge_fields: FieldMap) -> Result<()>;

    /// Remove a relation edge.
    async fn unlink(&self, from: &Edge, to: ObjectId) -> Result<()>;

    /// Traverse a relation. Returns the linked ids paired with their edge fields
    /// (transparently uses the reverse-edge index for `@inverse` fields).
    async fn get_links(&self, from: &Edge) -> Result<Vec<(ObjectId, FieldMap)>>;

    /// Batched relation traversal: for ONE relation `field` of `type_`, resolve
    /// the linked target ids for EACH source id in `ids`, returning one
    /// `Vec<ObjectId>` per input id in the SAME order. This is the id-only fast
    /// path that collapses what would otherwise be N separate [`get_links`] calls
    /// into a single store round-trip (e.g. resolving the `parent` of every
    /// comment on a page at once). Edge fields are intentionally dropped — callers
    /// that need them use [`get_links`].
    ///
    /// The default implementation simply loops [`get_links`] (correct, but N
    /// round-trips); the embedded adapter overrides it with the engine's native
    /// batched traversal so production never pays the N+1.
    async fn get_links_many(
        &self,
        type_: &TypeName,
        ids: &[ObjectId],
        field: &str,
    ) -> Result<Vec<Vec<ObjectId>>> {
        let mut out = Vec::with_capacity(ids.len());
        for &id in ids {
            let edge = Edge {
                type_name: type_.clone(),
                id,
                field: field.to_owned(),
            };
            let links = self.get_links(&edge).await?;
            out.push(links.into_iter().map(|(tid, _edge_fields)| tid).collect());
        }
        Ok(out)
    }

    /// Indexed single-predicate scan (maps to the engine's `filter_scan*` fast
    /// path). Returns matching objects.
    async fn filter(&self, spec: FilterSpec) -> Result<Vec<Object>>;

    /// Semantic / vector search over a `@vectorize`d field.
    async fn vector_search(&self, query: VectorQuery) -> Result<Vec<ScoredId>>;

    /// Whether this store answers [`vector_search`](Self::vector_search) at all: `false`
    /// when the adapter has no vectorizer and refuses every search up front. It is a fixed
    /// property of the adapter, not a health check — a store that searches can still fail
    /// one query. The public site offers search (the theme's `features.search`, the Search
    /// widget) only when this is `true`. Every adapter states it; there is no default.
    fn semantic_search(&self) -> bool;

    /// The store's head: the version of its latest commit, the number a feed
    /// [`Change`](crate::query::Change) carries as `version` for the commit that produced
    /// it (`0` before the first commit).
    ///
    ///   * A write that has returned is at or below the head read after it.
    ///   * The head never goes back, as long as the store is the same store (restoring
    ///     an older backup does take it back).
    ///   * A read issued after the head was read as `h` sees every commit `<= h`
    ///     (stored objects and their indexes; a vector search may briefly trail it).
    ///
    /// So a consumer that subscribes, then reads the head `h`, then reads state, holds
    /// state that reflects every change `<= h`, and every change `> h` arrives on its feed.
    async fn head_version(&self) -> Result<u64>;

    /// Subscribe to the change feed. Returns a `'static` boxed async stream of
    /// [`FeedEvent`]s: committed object changes (creates, field updates and
    /// deletes) in commit order, plus a
    /// [`FeedEvent::Resync`] wherever the adapter could not guarantee a lossless
    /// feed (see its docs for what a consumer must do). The stream ends only when
    /// the store is shutting down or the subscription can no longer be served.
    ///
    /// Relationship changes are not part of the feed: a `link` or `unlink`
    /// produces no event. rhypedb publishes one for them (rhypedb#66, an
    /// `Update` carrying the edge), and both adapters drop it, so a consumer
    /// sees exactly the object writes, as it always has. A writer whose links
    /// must reach the feed ends with an update of the object (the admin's
    /// "settling" update).
    async fn subscribe(&self, filter: SubscribeFilter) -> Result<BoxStream<'static, FeedEvent>>;
}
