//! `impl RhypeStore for RemoteStore`: each verb is one query (or, where the
//! protocol has no batched form, a loop of them) through the connection pool.

use async_trait::async_trait;
use futures_core::stream::BoxStream;
use rhypedb_client::QueryResult;

use ferropress_core::error::{CoreError, Result};
use ferropress_core::query::{Edge, FeedEvent, FilterSpec, ScoredId, SubscribeFilter, VectorQuery};
use ferropress_core::store::RhypeStore;
use ferropress_core::txn::{Transaction, TxnCommitted, txn_error};
use ferropress_core::value::{FieldMap, Object, ObjectId, TypeName};

use crate::conn::{one_object, shape_error};
use crate::convert::from_wire_object;
use crate::literal::require_type;
use crate::retry::Idempotency;
use crate::{RemoteStore, query, subscribe, txn};

/// The single object a `get`/`create`/`update` answers with.
pub(crate) fn single(what: &str, r: QueryResult) -> Result<Object> {
    one_object(what, r).map(from_wire_object)
}

/// The objects a list query answers with (`Single` counts as a list of one:
/// a to-one traversal may answer either way).
pub(crate) fn objects(what: &str, r: QueryResult) -> Result<Vec<Object>> {
    match r {
        QueryResult::Objects(v) => Ok(v.into_iter().map(from_wire_object).collect()),
        QueryResult::Single(o) => Ok(vec![from_wire_object(o)]),
        other => Err(shape_error(what, &other)),
    }
}

/// A void write (`delete`, `link`, `unlink`).
pub(crate) fn done(what: &str, r: QueryResult) -> Result<()> {
    match r {
        QueryResult::Done => Ok(()),
        other => Err(shape_error(what, &other)),
    }
}

impl RemoteStore {
    async fn run(&self, text: &str, idem: Idempotency) -> Result<QueryResult> {
        self.pool().query(text, idem).await
    }
}

#[async_trait]
impl RhypeStore for RemoteStore {
    async fn create(&self, type_: &TypeName, fields: FieldMap) -> Result<ObjectId> {
        let q = query::create(type_.as_str(), &fields)?;
        Ok(single("create", self.run(&q, Idempotency::Write).await?)?.id)
    }

    async fn create_batch(&self, type_: &TypeName, rows: Vec<FieldMap>) -> Result<Vec<ObjectId>> {
        if rows.is_empty() {
            require_type(type_.as_str())?;
            return Ok(Vec::new());
        }
        let q = query::create_batch(type_.as_str(), &rows)?;
        Ok(
            objects("create_batch", self.run(&q, Idempotency::Write).await?)?
                .into_iter()
                .map(|o| o.id)
                .collect(),
        )
    }

    /// One `Transaction` request (see the `txn` module).
    async fn transaction(&self, tx: Transaction) -> Result<TxnCommitted> {
        let wire = txn::build(&tx)?;
        match self.pool().transaction(&wire).await {
            Ok(result) => Ok(txn::committed(result)),
            Err(e) => Err(txn_error(e)),
        }
    }

    async fn get(&self, type_: &TypeName, id: ObjectId) -> Result<Object> {
        let q = query::get(type_.as_str(), id.0)?;
        single("get", self.run(&q, Idempotency::Read).await?)
    }

    /// One `Type.get_many([ids])` round trip. The server applies the engine's
    /// `get_many` contract: missing ids are skipped (one above `i64::MAX`
    /// too), and the result is sorted by id and deduplicated. No ids costs no
    /// round trip: the answer is empty, after the same unknown-type check.
    async fn get_many(&self, type_: &TypeName, ids: &[ObjectId]) -> Result<Vec<Object>> {
        require_type(type_.as_str())?;
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let ids: Vec<u64> = ids.iter().map(|id| id.0).collect();
        let q = query::get_many(type_.as_str(), &ids)?;
        objects("get_many", self.run(&q, Idempotency::Read).await?)
    }

    async fn scan(&self, type_: &TypeName) -> Result<Vec<Object>> {
        let q = query::scan(type_.as_str())?;
        objects("scan", self.run(&q, Idempotency::Read).await?)
    }

    async fn update(&self, type_: &TypeName, id: ObjectId, patch: FieldMap) -> Result<()> {
        let q = query::update(type_.as_str(), id.0, &patch)?;
        single("update", self.run(&q, Idempotency::Write).await?).map(|_| ())
    }

    async fn delete(&self, type_: &TypeName, id: ObjectId) -> Result<()> {
        let q = query::delete(type_.as_str(), id.0)?;
        done("delete", self.run(&q, Idempotency::Write).await?)
    }

    async fn link(&self, from: &Edge, to: ObjectId, edge_fields: FieldMap) -> Result<()> {
        let q = query::link(
            from.type_name.as_str(),
            from.id.0,
            &from.field,
            to.0,
            &edge_fields,
        )?;
        done("link", self.run(&q, Idempotency::Write).await?)
    }

    async fn unlink(&self, from: &Edge, to: ObjectId) -> Result<()> {
        let q = query::unlink(from.type_name.as_str(), from.id.0, &from.field, to.0)?;
        done("unlink", self.run(&q, Idempotency::Write).await?)
    }

    /// The relation's targets, via a `.field` traversal, sorted by target id as
    /// the engine's edge scan returns them. Like the engine, a missing SOURCE
    /// object yields no links (not `NotFound`). Edge fields are not carried by a
    /// traversal; the canonical schema declares none, and a relation that did
    /// would be refused rather than silently returned without them.
    async fn get_links(&self, from: &Edge) -> Result<Vec<(ObjectId, FieldMap)>> {
        let type_name = from.type_name.as_str();
        require_type(type_name)?;
        let shape = ferropress_schema_sdl::relation(type_name, &from.field)
            .map_err(|e| CoreError::Store(format!("canonical schema failed to parse: {e}")))?;
        match shape {
            None => {
                return Err(CoreError::Store(format!(
                    "field not found: '{}' on type '{type_name}'",
                    from.field
                )));
            }
            Some(s) if s.has_edge_fields => {
                return Err(CoreError::Store(format!(
                    "get_links on {type_name}.{}: the relation declares edge fields, which a \
                     remote traversal cannot return",
                    from.field
                )));
            }
            Some(_) => {}
        }
        let q = query::traverse(type_name, from.id.0, &from.field)?;
        let targets = match self.run(&q, Idempotency::Read).await {
            Ok(r) => objects("get_links", r)?,
            Err(CoreError::NotFound { type_name: t, id }) if t == type_name && id == from.id.0 => {
                return Ok(Vec::new());
            }
            Err(e) => return Err(e),
        };
        let mut ids: Vec<u64> = targets.into_iter().map(|o| o.id.0).collect();
        ids.sort_unstable();
        ids.dedup();
        Ok(ids
            .into_iter()
            .map(|id| (ObjectId(id), FieldMap::new()))
            .collect())
    }

    /// One traversal per source id; one group per input id, in input order, as
    /// the engine returns them. A batched source does not help here:
    /// `S.get_many([ids]).field` answers with the UNION of the targets, and the
    /// query language has no traversal that keeps them grouped by source.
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
            out.push(
                self.get_links(&edge)
                    .await?
                    .into_iter()
                    .map(|(t, _)| t)
                    .collect(),
            );
        }
        Ok(out)
    }

    async fn filter(&self, spec: FilterSpec) -> Result<Vec<Object>> {
        let q = query::filter(&spec)?;
        objects("filter", self.run(&q, Idempotency::Read).await?)
    }

    /// Server-side `.similar`. `ScoredId.distance` is the server's `score` (the
    /// index distance, lower is closer, as embedded); `rerank_score` passes
    /// through.
    async fn vector_search(&self, q: VectorQuery) -> Result<Vec<ScoredId>> {
        let text = query::similar(&q)?;
        match self.run(&text, Idempotency::Read).await? {
            QueryResult::Scored(rows) => Ok(rows
                .into_iter()
                .map(|(obj, score)| ScoredId {
                    id: ObjectId(obj.id),
                    distance: score.score,
                    rerank_score: score.rerank_score,
                })
                .collect()),
            // An empty pipeline answers with an empty plain list.
            QueryResult::Objects(v) if v.is_empty() => Ok(Vec::new()),
            other => Err(shape_error("vector_search", &other)),
        }
    }

    /// rhypedb-server embeds every committed write with its own vectorizer, so a remote
    /// store searches.
    fn semantic_search(&self) -> bool {
        true
    }

    /// One `HeadVersion` round trip (rhypedb's `GET /head` over the binary protocol).
    async fn head_version(&self) -> Result<u64> {
        self.pool().head_version().await
    }

    async fn subscribe(&self, filter: SubscribeFilter) -> Result<BoxStream<'static, FeedEvent>> {
        subscribe::open(self, filter).await
    }
}
