//! `RhypeStore::transaction` over rhypedb's `Transaction` frame.
//!
//! The port's [`Transaction`] becomes one `rhypedb_client::Transaction`, sent
//! as one request: the server stages every operation into one engine
//! `WriteTxn` and commits it as one, exactly as the embedded adapter does
//! in-process. A guard becomes the operation's `where` predicate
//! (`.rev == 36 && .theme_id == "t"`), which the server decides inside the
//! committing transaction. A guard that rejects, or finds its row gone, aborts
//! it with `transaction aborted: the guard of operation N …`, which
//! [`crate::error`] maps to `Conflict::Guard { op: N }`.
//!
//! Field values travel as JSON, which the server reads as the query-language
//! literal each stands for and coerces to the field's declared type, so they
//! are encoded exactly as [`crate::literal`] encodes them in query text, and
//! validated against the canonical schema the same way first.
//!
//! **Where this store differs from the embedded one**, all at the limits:
//!
//! - A request has a size cap in bytes (the client's frame limit) as well as
//!   the [`MAX_TXN_OPS`](ferropress_core::txn::MAX_TXN_OPS) operation cap; a
//!   transaction past it is refused as `Store` before anything is sent. The
//!   embedded store has no byte cap.
//! - The query language's integers stop at `i64::MAX`, so a `U64` value or
//!   guard above it is refused as `Store`, as in any remote write.
//! - A commit that keeps losing write conflicts is retried by the engine (as
//!   embedded) and then again by this adapter, with backoff
//!   ([`crate::retry`]), so it holds out longer under heavy contention.
//!
//! A server that predates transactions answers the frame as unknown, which is
//! `Unavailable` ([`crate::error::TRANSACTIONS_UNSUPPORTED`]); `connect`
//! already refuses such a server, so this is seen only if one is swapped in
//! under a running app. There is no fallback to one write at a time.

use base64::Engine as _;
use rhypedb_client::{Placeholder, Transaction as WireTxn, TxnOpResult, TxnTarget};
use serde_json::{Map, Number, Value as Json};

use ferropress_core::error::{CoreError, Result};
use ferropress_core::txn::{
    Guard, GuardValue, GuardedField, RowRef, Transaction, TxnCommitted, TxnOp, check_guard,
};
use ferropress_core::value::{FieldMap, ObjectId, Value, datetime_to_rfc3339};
use ferropress_schema_sdl::FieldKind;

use crate::literal::{check_write_field, ident, int_u64, require_type, string_lit};
use crate::query::link_relation;

/// A non-finite float has no literal (as in [`crate::literal`]).
fn float(f: f64) -> Result<Json> {
    Number::from_f64(f).map(Json::Number).ok_or_else(|| {
        CoreError::Store(format!(
            "non-finite float {f} cannot be expressed in rhypedb's query language"
        ))
    })
}

/// A u64 as a JSON integer, refused above `i64::MAX` as a literal is.
fn u64_json(n: u64) -> Result<Json> {
    int_u64(n)?;
    Ok(Json::from(n))
}

/// A `Json` field's value: containers verbatim, scalars as the literals they
/// stand for, a top-level JSON null refused ([`crate::literal`] says why).
fn json_value(j: &Json) -> Result<Json> {
    match j {
        Json::Null => Err(CoreError::Store(
            "a JSON null (`Value::Json(Null)`) cannot be written to a remote store: rhypedb's \
             query language has no JSON-null literal (its `null` clears the field), so it \
             would read back as `Value::Null`"
                .to_owned(),
        )),
        Json::Number(n) => match (n.as_i64(), n.as_u64(), n.as_f64()) {
            (Some(_), _, _) => Ok(j.clone()),
            (None, Some(u), _) => u64_json(u),
            (None, None, Some(f)) => float(f),
            _ => Err(CoreError::Store(format!(
                "JSON number {n} cannot be expressed in rhypedb's query language"
            ))),
        },
        _ => Ok(j.clone()),
    }
}

/// One core value as the JSON a transaction carries for it.
fn value_json(v: &Value) -> Result<Json> {
    Ok(match v {
        Value::Null => Json::Null,
        Value::String(s) => Json::String(s.clone()),
        Value::U32(n) => Json::from(*n),
        Value::U64(n) => u64_json(*n)?,
        Value::I32(n) => Json::from(*n),
        Value::I64(n) => Json::from(*n),
        Value::F32(f) => float(f64::from(*f))?,
        Value::F64(f) => float(*f)?,
        Value::Bool(b) => Json::Bool(*b),
        Value::Bytes(b) => Json::String(base64::engine::general_purpose::STANDARD.encode(b)),
        Value::DateTime(ms) => Json::String(datetime_to_rfc3339(*ms).ok_or_else(|| {
            CoreError::Store(format!(
                "DateTime {ms} ms is outside the RFC 3339 range and cannot be sent"
            ))
        })?),
        Value::Json(j) => json_value(j)?,
    })
}

/// The fields of a create or update, each validated against the schema first.
fn fields_json(type_name: &str, fields: &FieldMap) -> Result<Map<String, Json>> {
    let mut out = Map::new();
    for (key, value) in fields {
        check_write_field(type_name, key, value)?;
        out.insert(ident(key)?.to_owned(), value_json(value)?);
    }
    Ok(out)
}

/// A guard as a `where` predicate, checked against the schema first
/// ([`check_guard`], as the embedded store does): a caller's mistake must not
/// pass for a lost race.
fn guard_predicate(type_name: &str, guard: &Guard) -> Result<String> {
    check_guard(type_name, guard, |field| {
        Ok(
            match ferropress_schema_sdl::field_kind(type_name, field)
                .map_err(|e| CoreError::Store(format!("canonical schema failed to parse: {e}")))?
            {
                None => GuardedField::Missing,
                Some(FieldKind::Scalar(s)) => GuardedField::Scalar(s.name()),
                Some(_) => GuardedField::NotScalar,
            },
        )
    })?;
    let mut parts = Vec::with_capacity(guard.fields().len());
    for (field, value) in guard.fields() {
        let lit = match value {
            GuardValue::String(s) => string_lit(s),
            GuardValue::U32(n) => n.to_string(),
            GuardValue::U64(n) => int_u64(*n)?,
            GuardValue::I32(n) => n.to_string(),
            GuardValue::I64(n) => n.to_string(),
            GuardValue::Bool(b) => b.to_string(),
        };
        parts.push(format!(".{} == {lit}", ident(field)?));
    }
    Ok(parts.join(" && "))
}

/// Refuse a client-side transaction error (only the client's own builder
/// raises one) as a store error.
fn client_err(e: rhypedb_client::Error) -> CoreError {
    CoreError::Store(format!("building the transaction: {e}"))
}

/// The wire transaction for `txn`, validated as the embedded store would.
pub(crate) fn build(txn: &Transaction) -> Result<WireTxn> {
    txn.validate()?;
    let mut wire = WireTxn::new();
    // Each create's placeholder, by operation index, for the links that name
    // its row (`validate` has checked each names an earlier create).
    let mut placeholders: Vec<Option<Placeholder>> = vec![None; txn.len()];
    let target = |placeholders: &[Option<Placeholder>], r: &RowRef| -> TxnTarget {
        match r {
            RowRef::Existing(ObjectId(id)) => TxnTarget::from(*id),
            RowRef::Created { op } => placeholders[*op]
                .as_ref()
                .expect("validated: an earlier create")
                .into(),
        }
    };
    for (at, op) in txn.ops().iter().enumerate() {
        match op {
            TxnOp::Create { type_name, fields } => {
                let t = type_name.as_str();
                require_type(t)?;
                let made = wire
                    .create(ident(t)?, fields_json(t, fields)?)
                    .map_err(client_err)?;
                // Bind a placeholder only where a link names the row, so the
                // wire form of a transaction without links is unchanged.
                if names_created(txn, at) {
                    placeholders[at] = Some(made.placeholder());
                }
            }
            TxnOp::Link {
                type_name,
                from,
                field,
                to,
            } => {
                let t = type_name.as_str();
                let shape = link_relation(t, field)?;
                let (from, to) = (target(&placeholders, from), target(&placeholders, to));
                wire.link(ident(t)?, from, ident(&shape.target)?, to)
                    .field(ident(field)?);
            }
            TxnOp::Update {
                type_name,
                id,
                patch,
                guard,
            } => {
                let t = type_name.as_str();
                require_type(t)?;
                let predicate = guard.as_ref().map(|g| guard_predicate(t, g)).transpose()?;
                let update = wire
                    .update(ident(t)?, id.0, fields_json(t, patch)?)
                    .map_err(client_err)?;
                if let Some(p) = predicate {
                    update.only_if(&p);
                }
            }
            TxnOp::Delete {
                type_name,
                id,
                guard,
            } => {
                let t = type_name.as_str();
                require_type(t)?;
                let predicate = guard.as_ref().map(|g| guard_predicate(t, g)).transpose()?;
                let delete = wire.delete(ident(t)?, id.0);
                if let Some(p) = predicate {
                    delete.only_if(&p);
                }
            }
        }
    }
    Ok(wire)
}

/// Whether a link of `txn` names the row its create at `op` makes.
fn names_created(txn: &Transaction, op: usize) -> bool {
    let created = RowRef::Created { op };
    txn.ops()
        .iter()
        .any(|o| matches!(o, TxnOp::Link { from, to, .. } if *from == created || *to == created))
}

/// The created ids of a committed transaction, in operation order.
pub(crate) fn committed(result: rhypedb_client::TransactionResult) -> TxnCommitted {
    TxnCommitted {
        created: result
            .results
            .iter()
            .filter_map(|r| match r {
                TxnOpResult::Created { id, .. } => Some(ObjectId(*id)),
                _ => None,
            })
            .collect(),
    }
}

#[cfg(test)]
#[path = "txn_tests.rs"]
mod tests;
