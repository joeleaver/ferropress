//! Typed field readers over a stored [`Object`] — the one copy shared by the admin API and
//! the island API when they map store rows to DTOs.
//!
//! Each reader is variant-gated: a field that is absent, or present with a different
//! [`Value`] variant, reads as "nothing" (`None`, or `0` for the integer reader) rather than
//! being coerced. Timestamps are stored as `Value::DateTime` (epoch-millis) and returned raw;
//! callers format them only at their DTO boundary.

use ferropress_core::value::{Object, Value};

/// Read a `String` field, or `None` if it is absent or not a string.
pub(crate) fn str_field(obj: &Object, field: &str) -> Option<String> {
    match obj.get(field) {
        Some(Value::String(s)) => Some(s.clone()),
        _ => None,
    }
}

/// Read a `DateTime` field (epoch-millis), or `None` if it is absent or not a `DateTime`.
pub(crate) fn datetime_field(obj: &Object, field: &str) -> Option<i64> {
    obj.get(field).and_then(Value::as_datetime)
}

/// Read a `Json` field (e.g. `block_tree`), or `None` if it is absent or not Json.
pub(crate) fn json_field(obj: &Object, field: &str) -> Option<serde_json::Value> {
    match obj.get(field) {
        Some(Value::Json(j)) => Some(j.clone()),
        _ => None,
    }
}

/// Read an `i32` field (e.g. `menu_order`, `item_order`), defaulting to 0 when it is absent
/// or not an `I32`.
pub(crate) fn i32_field(obj: &Object, field: &str) -> i32 {
    match obj.get(field) {
        Some(Value::I32(n)) => *n,
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ferropress_core::value::{FieldMap, ObjectId, TypeName};

    /// One object carrying a field of every variant the readers care about.
    fn object() -> Object {
        let mut fields = FieldMap::new();
        fields.insert("title".to_owned(), Value::String("Hello".to_owned()));
        fields.insert("created_at".to_owned(), Value::DateTime(1_700_000_000_123));
        fields.insert("negative_at".to_owned(), Value::DateTime(-86_400_000));
        fields.insert("order".to_owned(), Value::I32(-7));
        fields.insert(
            "block_tree".to_owned(),
            Value::Json(serde_json::json!({"type": "root", "children": []})),
        );
        Object {
            type_name: TypeName::from("Post"),
            id: ObjectId(1),
            fields,
        }
    }

    #[test]
    fn datetime_field_returns_the_exact_stored_millis() {
        let obj = object();
        assert_eq!(datetime_field(&obj, "created_at"), Some(1_700_000_000_123));
        // Pre-epoch timestamps round-trip too (no clamping to 0).
        assert_eq!(datetime_field(&obj, "negative_at"), Some(-86_400_000));
    }

    #[test]
    fn datetime_field_is_none_for_absent_or_wrong_variant() {
        let obj = object();
        assert_eq!(datetime_field(&obj, "missing"), None);
        // A string or integer is never read as a timestamp.
        assert_eq!(datetime_field(&obj, "title"), None);
        assert_eq!(datetime_field(&obj, "order"), None);
    }

    #[test]
    fn str_field_reads_only_strings() {
        let obj = object();
        assert_eq!(str_field(&obj, "title").as_deref(), Some("Hello"));
        assert_eq!(str_field(&obj, "created_at"), None);
        assert_eq!(str_field(&obj, "missing"), None);
    }

    #[test]
    fn json_field_reads_only_json() {
        let obj = object();
        assert_eq!(
            json_field(&obj, "block_tree"),
            Some(serde_json::json!({"type": "root", "children": []}))
        );
        assert_eq!(json_field(&obj, "title"), None);
        assert_eq!(json_field(&obj, "missing"), None);
    }

    #[test]
    fn i32_field_reads_i32_and_defaults_to_zero() {
        let obj = object();
        assert_eq!(i32_field(&obj, "order"), -7);
        assert_eq!(i32_field(&obj, "created_at"), 0);
        assert_eq!(i32_field(&obj, "missing"), 0);
    }
}
