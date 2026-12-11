//! Encoding core values as rhypedb query-language literals.
//!
//! Every query the adapter sends is TEXT, so every interpolated piece goes
//! through this module — nothing is ever `format!`-ed into a query raw:
//!
//!   * identifiers (type and field names) cannot be escaped in the grammar, so
//!     they are VALIDATED (`[A-Za-z_][A-Za-z0-9_]*`) and refused otherwise;
//!   * string literals escape exactly `\` and `"` (the grammar's only
//!     load-bearing escapes; raw newlines, tabs and any Unicode are legal inside
//!     a literal, and escaping the backslash first keeps a user's literal `\n`
//!     two characters rather than a newline);
//!   * `DateTime` is written as an RFC 3339 string (millisecond-exact; the server
//!     coerces it by the field's declared type), `Bytes` as a standard base64
//!     string (likewise coerced), `Json` containers inline (serde_json output,
//!     which the parser re-validates), JSON scalars as ordinary literals;
//!   * values the grammar cannot represent fail with an explicit
//!     [`CoreError::Store`] instead of being approximated: a `u64` above
//!     `i64::MAX` (integer literals are i64), a non-finite float, a `DateTime`
//!     outside RFC 3339's range, and a top-level JSON `null` (`Value::Json(Null)`):
//!     the grammar's `null` is a field-level Null and a JSON literal must be a
//!     container, so no text can store a JSON null, and sending `null` would
//!     silently turn it into `Value::Null` (nested nulls inside a container are
//!     fine).
//!
//! Writes are additionally checked against the canonical schema
//! ([`check_write_field`], and [`check_edge_field`] for a link's edge fields)
//! with the embedded engine's exact strictness, because
//! the server coerces a literal into the field's declared type and would
//! otherwise silently accept, say, a `U32` value for a `u64` field that the
//! embedded engine rejects with `TypeMismatch`.

use base64::Engine as _;
use ferropress_core::error::{CoreError, Result};
use ferropress_core::value::{FieldMap, Value, datetime_to_rfc3339};
use ferropress_schema_sdl::{FieldKind, ScalarKind};

/// Validate a type or field name for interpolation. The grammar's identifiers
/// are alphanumeric-or-underscore; we accept only the ASCII subset the schema
/// itself uses, so nothing else can ever reach the query text.
pub(crate) fn ident(name: &str) -> Result<&str> {
    let mut chars = name.chars();
    let valid = matches!(chars.next(), Some(c) if c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_');
    if valid {
        Ok(name)
    } else {
        Err(CoreError::Store(format!(
            "invalid identifier {name:?}: type and field names must match [A-Za-z_][A-Za-z0-9_]*"
        )))
    }
}

/// A quoted string literal. Escapes `\` then `"`; everything else is literal.
pub(crate) fn string_lit(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            other => out.push(other),
        }
    }
    out.push('"');
    out
}

/// An object-id literal (`T.get(<id>)`, each id of `T.get_many([...])`, a
/// link target's `Tgt.get(<id>)`). The grammar reads an id as an unsigned
/// decimal in the full `u64` range (unlike a field value's integer, which is
/// an i64), so every id is expressible: one no object has is simply missing,
/// as it is on the embedded store.
pub(crate) fn id_lit(id: u64) -> String {
    id.to_string()
}

pub(crate) fn int_u64(n: u64) -> Result<String> {
    i64::try_from(n).map(|n| n.to_string()).map_err(|_| {
        CoreError::Store(format!(
            "u64 value {n} exceeds i64::MAX: rhypedb's query language has only i64 integer \
             literals, so it cannot be sent to a remote store"
        ))
    })
}

fn float(f: f64) -> Result<String> {
    if !f.is_finite() {
        return Err(CoreError::Store(format!(
            "non-finite float {f} cannot be expressed in rhypedb's query language"
        )));
    }
    // `{:?}` always yields a `.` or an exponent (`1.0`, `1e300`), which the
    // grammar needs to read a float rather than an integer, and round-trips
    // exactly (shortest representation that parses back to the same f64).
    Ok(format!("{f:?}"))
}

/// A JSON value inline. Containers go verbatim (serde_json output is valid JSON
/// and the parser re-validates it); scalars use the ordinary literals the server
/// coerces into a `Json` field. A top-level JSON `null` has no literal (module
/// docs) and is refused rather than stored as a field-level Null.
fn json_lit(j: &serde_json::Value) -> Result<String> {
    Ok(match j {
        serde_json::Value::Null => {
            return Err(CoreError::Store(
                "a JSON null (`Value::Json(Null)`) cannot be written to a remote store: \
                 rhypedb's query language has no JSON-null literal (its `null` clears the \
                 field), so it would read back as `Value::Null`"
                    .to_owned(),
            ));
        }
        serde_json::Value::Bool(b) => b.to_string(),
        serde_json::Value::String(s) => string_lit(s),
        serde_json::Value::Number(n) => match (n.as_i64(), n.as_u64(), n.as_f64()) {
            (Some(i), _, _) => i.to_string(),
            (None, Some(u), _) => int_u64(u)?,
            (None, None, Some(f)) => float(f)?,
            _ => {
                return Err(CoreError::Store(format!(
                    "JSON number {n} cannot be expressed in rhypedb's query language"
                )));
            }
        },
        serde_json::Value::Array(_) | serde_json::Value::Object(_) => serde_json::to_string(j)
            .map_err(|e| CoreError::Store(format!("serializing a Json value: {e}")))?,
    })
}

/// Any core value as a literal (writes and filter predicates).
pub(crate) fn value_lit(v: &Value) -> Result<String> {
    Ok(match v {
        Value::Null => "null".to_owned(),
        Value::String(s) => string_lit(s),
        Value::U32(n) => n.to_string(),
        Value::U64(n) => int_u64(*n)?,
        Value::I32(n) => n.to_string(),
        Value::I64(n) => n.to_string(),
        Value::F32(f) => float(f64::from(*f))?,
        Value::F64(f) => float(*f)?,
        Value::Bool(b) => b.to_string(),
        Value::Bytes(b) => string_lit(&base64::engine::general_purpose::STANDARD.encode(b)),
        Value::DateTime(ms) => string_lit(&datetime_to_rfc3339(*ms).ok_or_else(|| {
            CoreError::Store(format!(
                "DateTime {ms} ms is outside the RFC 3339 range and cannot be sent"
            ))
        })?),
        Value::Json(j) => json_lit(j)?,
    })
}

/// The engine's name for a value's type (`rhypedb Value::type_name`), used in
/// mirrored `TypeMismatch` details so both adapters report identical text.
fn engine_type_name(v: &Value) -> &'static str {
    match v {
        Value::String(_) => "String",
        Value::U32(_) => "u32",
        Value::U64(_) => "u64",
        Value::I32(_) => "i32",
        Value::I64(_) => "i64",
        Value::F32(_) => "f32",
        Value::F64(_) => "f64",
        Value::Bool(_) => "Bool",
        Value::Bytes(_) => "Bytes",
        Value::DateTime(_) => "DateTime",
        Value::Json(_) => "Json",
        Value::Null => "Null",
    }
}

fn schema_err(e: String) -> CoreError {
    CoreError::Store(format!("canonical schema failed to parse: {e}"))
}

/// `TypeNotFound` exactly as the embedded adapter maps it.
pub(crate) fn require_type(type_name: &str) -> Result<()> {
    if ferropress_schema_sdl::has_type(type_name).map_err(schema_err)? {
        Ok(())
    } else {
        Err(CoreError::NotFound {
            type_name: type_name.to_owned(),
            id: 0,
        })
    }
}

/// Validate one written field exactly as the embedded engine's `validate_value`
/// and relation staging do, producing the same `CoreError`s.
pub(crate) fn check_write_field(type_name: &str, field: &str, value: &Value) -> Result<()> {
    let mismatch = |expected: String| CoreError::TypeMismatch {
        type_name: String::new(),
        field: field.to_owned(),
        detail: format!("expected {expected}, got {}", engine_type_name(value)),
    };
    let Some(kind) = ferropress_schema_sdl::field_kind(type_name, field).map_err(schema_err)?
    else {
        return Err(CoreError::Store(format!(
            "field not found: '{field}' on type '{type_name}'"
        )));
    };
    // Same two-stage order as the engine: `validate_value` (Null always passes;
    // a non-Null is checked against the declared kind), then the staging pass
    // (inverse relations and vectors are never writable, Null included; a
    // relation id must be non-negative).
    let is_null = matches!(value, Value::Null);
    let is_int = matches!(
        value,
        Value::U32(_) | Value::U64(_) | Value::I32(_) | Value::I64(_)
    );
    let negative =
        matches!(value, Value::I32(n) if *n < 0) || matches!(value, Value::I64(n) if *n < 0);
    match kind {
        FieldKind::Vector if is_null => Err(mismatch("scalar or relation".to_owned())),
        FieldKind::Vector => Err(mismatch("scalar".to_owned())),
        FieldKind::Relation { .. } if !is_null && !is_int => {
            Err(mismatch("relation target id (integer)".to_owned()))
        }
        FieldKind::Relation { inverse: true } => {
            Err(mismatch("scalar (inverse fields are virtual)".to_owned()))
        }
        FieldKind::Relation { inverse: false } if negative => Err(mismatch(
            "relation target id (non-negative integer)".to_owned(),
        )),
        FieldKind::Relation { inverse: false } => Ok(()),
        FieldKind::Scalar(scalar) => check_scalar(field, scalar, value),
    }
}

/// Validate one edge-field value of a link on relation `type_name.field`
/// exactly as the embedded engine's link staging does: an undeclared edge field
/// is `field not found` on type `T.field`, and a value of the wrong variant is
/// `TypeMismatch` (Null always passes).
pub(crate) fn check_edge_field(
    type_name: &str,
    field: &str,
    edge: &str,
    value: &Value,
) -> Result<()> {
    match ferropress_schema_sdl::edge_field_kind(type_name, field, edge).map_err(schema_err)? {
        None => Err(CoreError::Store(format!(
            "field not found: '{edge}' on type '{type_name}.{field}'"
        ))),
        Some(scalar) => check_scalar(edge, scalar, value),
    }
}

/// The engine's scalar check (`validate_value` / `validate_edge_value`): Null
/// always passes; otherwise the value's variant must be the declared type's.
fn check_scalar(field: &str, scalar: ScalarKind, value: &Value) -> Result<()> {
    let ok = matches!(
        (scalar, value),
        (_, Value::Null)
            | (ScalarKind::String, Value::String(_))
            | (ScalarKind::U32, Value::U32(_))
            | (ScalarKind::U64, Value::U64(_))
            | (ScalarKind::I32, Value::I32(_))
            | (ScalarKind::I64, Value::I64(_))
            | (ScalarKind::F32, Value::F32(_))
            | (ScalarKind::F64, Value::F64(_))
            | (ScalarKind::Bool, Value::Bool(_))
            | (ScalarKind::Bytes, Value::Bytes(_))
            | (ScalarKind::DateTime, Value::DateTime(_))
            | (ScalarKind::Json, Value::Json(_))
    );
    if ok {
        Ok(())
    } else {
        Err(CoreError::TypeMismatch {
            type_name: String::new(),
            field: field.to_owned(),
            detail: format!("expected {scalar:?}, got {}", engine_type_name(value)),
        })
    }
}

/// A `{field: literal, ...}` object literal for a create/update of `type_name`,
/// every field validated first. Keys are emitted sorted so the text is
/// deterministic.
pub(crate) fn fields_lit(type_name: &str, fields: &FieldMap) -> Result<String> {
    let mut keys: Vec<&String> = fields.keys().collect();
    keys.sort();
    let mut parts = Vec::with_capacity(keys.len());
    for key in keys {
        let value = &fields[key];
        check_write_field(type_name, key, value)?;
        parts.push(format!("{}: {}", ident(key)?, value_lit(value)?));
    }
    Ok(format!("{{{}}}", parts.join(", ")))
}

#[cfg(test)]
#[path = "literal_tests.rs"]
mod tests;
