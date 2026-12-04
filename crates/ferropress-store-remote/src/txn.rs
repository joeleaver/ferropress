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
//! A server that predates transactions answers the frame as unknown, which is
//! `Unavailable` ([`crate::error::TRANSACTIONS_UNSUPPORTED`]); `connect`
//! already refuses such a server, so this is seen only if one is swapped in
//! under a running app. There is no fallback to one write at a time.

use base64::Engine as _;
use rhypedb_client::{Transaction as WireTxn, TxnOpResult};
use serde_json::{Map, Number, Value as Json};

use ferropress_core::error::{CoreError, Result};
use ferropress_core::txn::{Guard, GuardValue, Transaction, TxnCommitted, TxnOp};
use ferropress_core::value::{FieldMap, ObjectId, Value, datetime_to_rfc3339};
use ferropress_schema_sdl::{FieldKind, ScalarKind};

use crate::literal::{check_write_field, ident, int_u64, require_type, string_lit};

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

fn guard_kind(v: &GuardValue) -> ScalarKind {
    match v {
        GuardValue::String(_) => ScalarKind::String,
        GuardValue::U32(_) => ScalarKind::U32,
        GuardValue::U64(_) => ScalarKind::U64,
        GuardValue::I32(_) => ScalarKind::I32,
        GuardValue::I64(_) => ScalarKind::I64,
        GuardValue::Bool(_) => ScalarKind::Bool,
    }
}

/// A guard as a `where` predicate, every field checked against the schema
/// first, with the embedded adapter's messages: a caller's mistake must not
/// pass for a lost race.
fn guard_predicate(type_name: &str, guard: &Guard) -> Result<String> {
    let mut parts = Vec::with_capacity(guard.fields().len());
    for (field, value) in guard.fields() {
        let kind = ferropress_schema_sdl::field_kind(type_name, field)
            .map_err(|e| CoreError::Store(format!("canonical schema failed to parse: {e}")))?;
        let declared = match kind {
            None => {
                return Err(CoreError::Store(format!(
                    "field not found: '{field}' on type '{type_name}'"
                )));
            }
            Some(FieldKind::Scalar(s)) => Some(s),
            Some(_) => None,
        };
        if declared != Some(guard_kind(value)) {
            return Err(CoreError::TypeMismatch {
                type_name: String::new(),
                field: field.clone(),
                detail: match declared {
                    Some(s) => format!("guard expects {s:?}, got {}", value.type_name()),
                    None => format!(
                        "guard needs a scalar field, got {} for a non-scalar field",
                        value.type_name()
                    ),
                },
            });
        }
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
    txn.check_size()?;
    let mut wire = WireTxn::new();
    for op in txn.ops() {
        match op {
            TxnOp::Create { type_name, fields } => {
                let t = type_name.as_str();
                require_type(t)?;
                wire.create(ident(t)?, fields_json(t, fields)?)
                    .map_err(client_err)?;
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
