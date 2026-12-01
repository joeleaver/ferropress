//! Query / mutation support types for the `RhypeStore` port: filter specs,
//! vector queries, link edges, and the change-feed event. All in core's own
//! vocabulary; the embedded adapter maps these onto `filter_scan*`,
//! `Vectorizer::search_*`, `link`/`get_links`, and the `ChangeEvent` stream.

use crate::value::{ObjectId, TypeName, Value};

/// A single-field comparison, mirroring rhypedb's storage `CompareOp`
/// (Eq/Ne/Lt/Le/Gt/Ge). The adapter forwards it to the matching `filter_scan*`
/// fast path (integer / bool / float / str / bytes pushdown).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Compare {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

/// A typed-scan request: "objects of `type_name` where `field` `op` `value`,
/// up to `limit`". Deliberately single-predicate to match the engine's indexed
/// `filter_scan*` surface; compound predicates are composed by the caller (or
/// land in a later query-language pass via `rhypedb-query`).
#[derive(Debug, Clone)]
pub struct FilterSpec {
    pub type_name: TypeName,
    pub field: String,
    pub op: Compare,
    pub value: Value,
    pub limit: Option<usize>,
}

/// A semantic-search request against a `@vectorize`d field. `restrict` optionally
/// constrains the candidate set to a pre-filtered id list (the engine takes an
/// exact brute-force path for small restrict sets).
#[derive(Debug, Clone)]
pub struct VectorQuery {
    pub type_name: TypeName,
    /// The Vector field to search (e.g. `"search"`).
    pub vector_field: String,
    pub query_text: String,
    pub k: usize,
    pub ef: usize,
    /// Re-score the ANN candidates against the exact full-precision vectors
    /// before returning (cheap, always available). Unrelated to the engine's
    /// optional cross-encoder, which is store configuration, not per query.
    pub exact_rescore: bool,
    pub restrict: Option<Vec<ObjectId>>,
}

/// One ranked hit from a vector search. A result list is already in rank
/// order: hits with a `rerank_score` first (by that score, descending), then
/// the rest by `distance` ascending. Callers keep that order; they never
/// re-sort by either number, because the two are on unrelated scales.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScoredId {
    pub id: ObjectId,
    /// The index metric's distance between the query and this object. LOWER
    /// is closer.
    pub distance: f32,
    /// The cross-encoder's text-relevance score, present only when the store
    /// has a cross-encoder configured and it ran for this hit. HIGHER is more
    /// relevant; not comparable with `distance`.
    pub rerank_score: Option<f32>,
}

/// Identifies one end of a relation traversal: "the `field` relation of
/// `(type_name, id)`". Used by `link`/`unlink`/`get_links`.
#[derive(Debug, Clone)]
pub struct Edge {
    pub type_name: TypeName,
    pub id: ObjectId,
    pub field: String,
}

/// Filter for the change subscription, mirroring rhypedb's `SubscriptionFilter`.
#[derive(Debug, Clone, Default)]
pub struct SubscribeFilter {
    pub type_name: Option<TypeName>,
    pub object_id: Option<ObjectId>,
    /// Empty = all kinds.
    pub kinds: Vec<ChangeKind>,
    /// Drop changes carrying this write [origin](Change::origin) (`None` = no
    /// origin filter). This is the loop-breaker for a subscriber that also writes
    /// in reaction to the feed: the action-hook bridge sets it to
    /// [`PLUGIN_ORIGIN`](crate::plugin_caps::PLUGIN_ORIGIN) so a plugin's own
    /// writes never re-trigger an action. An untagged change (`origin = None`) is
    /// never excluded, so the regen loop (which leaves this `None`) still sees
    /// every write.
    pub exclude_origin: Option<u64>,
}

/// The kind of a change event (mirrors rhypedb `ChangeKind`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChangeKind {
    Create,
    Update,
    Delete,
}

/// A committed change, mirroring rhypedb's `ChangeEvent`. The regen loop in
/// `ferropress-serve` consumes a stream of these to invalidate exactly the
/// affected prerendered pages, and the hook bridge turns them into action hooks.
///
/// `fields` is the changed object's **scalar fields as JSON** — the engine's own
/// query-boundary projection (`Bytes` → base64, `DateTime` → RFC3339, `Json`
/// inline), so it is carried as `serde_json::Value` (a JSON object), NOT core
/// [`Value`](crate::value::Value): the change feed is a JSON delta, and a plugin
/// hook receives it as JSON directly. Relation/vector fields are not published.
/// Present on create/update and (since the engine populates it) on **delete** too
/// — which is what lets a deletion be mapped back to its page for cache eviction.
#[derive(Debug, Clone)]
pub struct Change {
    pub version: u64,
    pub kind: ChangeKind,
    pub type_name: TypeName,
    pub object_id: ObjectId,
    pub fields: Option<serde_json::Value>,
    /// The opaque write **origin** the mutating verb stamped on this change, or
    /// `None` for an untagged (first-party) write. Ferropress stamps
    /// [`PLUGIN_ORIGIN`](crate::plugin_caps::PLUGIN_ORIGIN) on plugin writes; the
    /// action-hook bridge uses it (both via [`SubscribeFilter::exclude_origin`]
    /// and a belt-and-suspenders check) to avoid re-dispatching a plugin's own
    /// write. See [`PLUGIN_ORIGIN`](crate::plugin_caps::PLUGIN_ORIGIN).
    pub origin: Option<u64>,
}

/// One item of the change feed a [`RhypeStore::subscribe`](crate::RhypeStore::subscribe)
/// stream yields.
///
/// A feed is a delta stream, so a consumer that keeps derived state (the live
/// in-memory indexes, the prerender cache) is only correct if it saw EVERY change.
/// When an adapter cannot guarantee that — a remote store's subscription
/// connection dropped and was re-established, or the server reported that this
/// subscriber lagged and events were discarded — it yields [`FeedEvent::Resync`]
/// at the point of the gap. The stream then continues with live changes from the
/// re-established subscription. A consumer MUST treat `Resync` as "changes may
/// have been missed before this point": rebuild all derived state from the store
/// (reads after the `Resync` see at least everything committed before it), never
/// try to patch it incrementally.
///
/// The embedded adapter never yields `Resync` (its in-process feed is lossless).
#[derive(Debug, Clone)]
pub enum FeedEvent {
    /// A committed change.
    Change(Change),
    /// Changes may have been missed before this point; rebuild derived state.
    Resync {
        /// Why the gap happened (for logs), e.g. "subscription reconnected".
        reason: String,
    },
}
