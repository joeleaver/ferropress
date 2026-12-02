//! The rhypedb query text for each port operation. Every interpolated piece goes
//! through [`crate::literal`]; nothing reaches the text unvalidated or unescaped.

use ferropress_core::error::{CoreError, Result};
use ferropress_core::query::{Compare, FilterSpec, VectorQuery};
use ferropress_core::value::{FieldMap, Value};
use ferropress_schema_sdl::{FieldKind, RelationShape};

use crate::literal::{
    check_edge_field, fields_lit, id_lit, ident, require_type, string_lit, value_lit,
};

/// `T.get(id)`.
pub(crate) fn get(type_name: &str, id: u64) -> Result<String> {
    Ok(format!("{}.get({})", ident(type_name)?, id_lit(id)?))
}

/// `T.get_many([id, ...])`: the existing objects among `ids`, in ascending id
/// order with duplicates removed, missing ids skipped (the engine's
/// `Database::get_many` contract, evaluated server-side).
pub(crate) fn get_many(type_name: &str, ids: &[u64]) -> Result<String> {
    let ids = ids
        .iter()
        .map(|&id| id_lit(id))
        .collect::<Result<Vec<_>>>()?;
    Ok(format!(
        "{}.get_many([{}])",
        ident(type_name)?,
        ids.join(", ")
    ))
}

/// `T` (every live object of the type).
pub(crate) fn scan(type_name: &str) -> Result<String> {
    Ok(ident(type_name)?.to_owned())
}

/// `T.create({...})`.
pub(crate) fn create(type_name: &str, fields: &FieldMap) -> Result<String> {
    require_type(type_name)?;
    Ok(format!(
        "{}.create({})",
        ident(type_name)?,
        fields_lit(type_name, fields)?
    ))
}

/// `T.create_batch([{...}, ...])`.
pub(crate) fn create_batch(type_name: &str, rows: &[FieldMap]) -> Result<String> {
    require_type(type_name)?;
    let rows = rows
        .iter()
        .map(|r| fields_lit(type_name, r))
        .collect::<Result<Vec<_>>>()?;
    Ok(format!(
        "{}.create_batch([{}])",
        ident(type_name)?,
        rows.join(", ")
    ))
}

/// `T.get(id).update({...})`.
pub(crate) fn update(type_name: &str, id: u64, patch: &FieldMap) -> Result<String> {
    require_type(type_name)?;
    Ok(format!(
        "{}.update({})",
        get(type_name, id)?,
        fields_lit(type_name, patch)?
    ))
}

/// `T.get(id).delete()`.
pub(crate) fn delete(type_name: &str, id: u64) -> Result<String> {
    Ok(format!("{}.delete()", get(type_name, id)?))
}

/// `S.get(id).field` — the relation's targets.
pub(crate) fn traverse(type_name: &str, id: u64, field: &str) -> Result<String> {
    Ok(format!("{}.{}", get(type_name, id)?, ident(field)?))
}

fn schema_err(e: String) -> CoreError {
    CoreError::Store(format!("canonical schema failed to parse: {e}"))
}

/// Resolve the relation `type_name.field` for a link/unlink, refusing what the
/// query language cannot express unambiguously.
///
/// rhypedb's `.link(Tgt.get(id))` / `.unlink(Tgt.get(id))` names NO field: the
/// server picks the relation from (source type, target type) and refuses when
/// several relation fields of the source type point at the target type. Where
/// that is the case (today `Page.parent`/`Page.children` and
/// `MenuItem.parent`/`MenuItem.children`), this returns an explicit error rather
/// than letting the server guess. Lifted upstream by rhypedb#68
/// (`.link(.field, Tgt.get(id))`).
pub(crate) fn link_relation(type_name: &str, field: &str) -> Result<RelationShape> {
    require_type(type_name)?;
    let Some(shape) = ferropress_schema_sdl::relation(type_name, field).map_err(schema_err)? else {
        return Err(
            match ferropress_schema_sdl::field_kind(type_name, field).map_err(schema_err)? {
                None => {
                    CoreError::Store(format!("field not found: '{field}' on type '{type_name}'"))
                }
                Some(FieldKind::Scalar(_) | FieldKind::Vector | FieldKind::Relation { .. }) => {
                    CoreError::Store(format!(
                        "field '{field}' on type '{type_name}' is not a relation"
                    ))
                }
            },
        );
    };
    if shape.inverse {
        return Err(CoreError::Store(format!(
            "{type_name}.{field} is a virtual @inverse relation; link through its forward side"
        )));
    }
    if !shape.same_target_siblings.is_empty() {
        return Err(CoreError::Store(format!(
            "cannot link {type_name}.{field} on a remote store: rhypedb's query language picks \
             the relation by target type, and {type_name} has several relations to {target} \
             ({field}, {others}); needs rhypedb#68 (`.link(.field, {target}.get(id))`)",
            target = shape.target,
            others = shape.same_target_siblings.join(", "),
        )));
    }
    Ok(shape)
}

/// `S.get(id).link(Tgt.get(to)[, {edge}])`.
pub(crate) fn link(
    type_name: &str,
    id: u64,
    field: &str,
    to: u64,
    edge_fields: &FieldMap,
) -> Result<String> {
    let shape = link_relation(type_name, field)?;
    let edge = if edge_fields.is_empty() {
        String::new()
    } else {
        // Each edge value is checked against the relation's declared edge
        // fields first, with the engine's strictness: the server would coerce a
        // literal into the declared type and so accept a variant the embedded
        // engine rejects with `TypeMismatch`.
        let mut keys: Vec<&String> = edge_fields.keys().collect();
        keys.sort();
        let parts = keys
            .into_iter()
            .map(|k| {
                let value = &edge_fields[k];
                check_edge_field(type_name, field, k, value)?;
                Ok(format!("{}: {}", ident(k)?, value_lit(value)?))
            })
            .collect::<Result<Vec<_>>>()?;
        format!(", {{{}}}", parts.join(", "))
    };
    Ok(format!(
        "{}.link({}{edge})",
        get(type_name, id)?,
        get(&shape.target, to)?
    ))
}

/// `S.get(id).unlink(Tgt.get(to))`.
pub(crate) fn unlink(type_name: &str, id: u64, field: &str, to: u64) -> Result<String> {
    let shape = link_relation(type_name, field)?;
    Ok(format!(
        "{}.unlink({})",
        get(type_name, id)?,
        get(&shape.target, to)?
    ))
}

/// `T.filter(.f <op> <lit>)[.limit(n)]`.
pub(crate) fn filter(spec: &FilterSpec) -> Result<String> {
    // The same refusals as the embedded adapter's typed `filter_scan*` dispatch,
    // with its exact messages, plus Bytes: the query language has no bytes
    // comparison literal (a string literal compares as a string).
    match &spec.value {
        Value::Json(_) => {
            return Err(CoreError::Store(
                "filter predicate value cannot be Json: JSON has no total order, so there is \
                 no filter_scan path (and a Json field cannot be @indexed)"
                    .to_owned(),
            ));
        }
        Value::Null => {
            return Err(CoreError::Store(
                "filter predicate value cannot be Null: no filter_scan path exists for a \
                 null literal"
                    .to_owned(),
            ));
        }
        Value::Bytes(_) => {
            return Err(CoreError::Store(
                "filter predicate value cannot be Bytes on a remote store: rhypedb's query \
                 language has no bytes comparison literal"
                    .to_owned(),
            ));
        }
        Value::U64(n) if i64::try_from(*n).is_err() => {
            return Err(CoreError::Store(format!(
                "filter predicate u64 value {n} exceeds i64::MAX"
            )));
        }
        _ => {}
    }
    let op = match spec.op {
        Compare::Eq => "==",
        Compare::Ne => "!=",
        Compare::Lt => "<",
        Compare::Le => "<=",
        Compare::Gt => ">",
        Compare::Ge => ">=",
    };
    let mut q = format!(
        "{}.filter(.{} {op} {})",
        ident(spec.type_name.as_str())?,
        ident(&spec.field)?,
        value_lit(&spec.value)?
    );
    if let Some(n) = spec.limit {
        q.push_str(&format!(".limit({n})"));
    }
    Ok(q)
}

/// `T.similar(.f, "text", k: K, ef: E, rerank: R)`.
///
/// `exact_rescore` maps onto `rerank` (the full-precision re-score pool):
/// `true` re-scores the `k` retrieved candidates exactly (`rerank: k`, which
/// keeps the pool at `k`, as the embedded `search_text(k, .., exact_rescore)`
/// does); `false` sends an explicit `rerank: 0` so a server-wide
/// `RHYPEDB_RERANK` default cannot switch it on. `ef` is always explicit.
/// A `restrict` set has no query-language form and is refused.
pub(crate) fn similar(q: &VectorQuery) -> Result<String> {
    if q.restrict.is_some() {
        return Err(CoreError::Store(
            "vector_search with `restrict` is not supported on a remote store: rhypedb's query \
             language has no id-set restriction for `.similar`"
                .to_owned(),
        ));
    }
    let rerank = if q.exact_rescore { q.k } else { 0 };
    Ok(format!(
        "{}.similar(.{}, {}, k: {}, ef: {}, rerank: {rerank})",
        ident(q.type_name.as_str())?,
        ident(&q.vector_field)?,
        string_lit(&q.query_text),
        q.k,
        q.ef
    ))
}

#[cfg(test)]
#[path = "query_tests.rs"]
mod tests;
