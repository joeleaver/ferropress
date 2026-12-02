//! Translation between rhypedb's wire types and core's. Nothing here is
//! re-exported: rhypedb types stop at this crate's boundary.

use ferropress_core::query::{Change, ChangeKind, SubscribeFilter};
use ferropress_core::value::{FieldMap, Object, ObjectId, TypeName, Value};
use rhypedb_client::{ChangeKind as WireChangeKind, ChangeNotification, SubscriptionFilter};
use rhypedb_wire::object::{Object as WireObject, Value as WireValue};

/// Wire value -> core value. Total and 1:1 (core mirrors rhypedb's runtime
/// variants exactly, as in the embedded adapter).
pub(crate) fn from_wire_value(v: WireValue) -> Value {
    match v {
        WireValue::Null => Value::Null,
        WireValue::String(s) => Value::String(s),
        WireValue::U32(n) => Value::U32(n),
        WireValue::U64(n) => Value::U64(n),
        WireValue::I32(n) => Value::I32(n),
        WireValue::I64(n) => Value::I64(n),
        WireValue::F32(n) => Value::F32(n),
        WireValue::F64(n) => Value::F64(n),
        WireValue::Bool(b) => Value::Bool(b),
        WireValue::Bytes(b) => Value::Bytes(b.to_vec()),
        WireValue::DateTime(ms) => Value::DateTime(ms),
        WireValue::Json(j) => Value::Json(j),
    }
}

/// Wire object -> core object. Decodes a lazily-carried field blob first, so a
/// fast-path object never surfaces with an empty field map.
pub(crate) fn from_wire_object(mut obj: WireObject) -> Object {
    obj.ensure_fields_deserialized();
    Object {
        type_name: TypeName(obj.type_name),
        id: ObjectId(obj.id),
        fields: obj
            .fields
            .into_iter()
            .map(|(k, v)| (k, from_wire_value(v)))
            .collect::<FieldMap>(),
    }
}

/// core filter -> wire filter. `exclude_origin` is carried too: the client
/// applies it on receipt (the wire filter itself has no origin field).
pub(crate) fn to_subscription_filter(filter: SubscribeFilter) -> SubscriptionFilter {
    SubscriptionFilter {
        type_name: filter.type_name.map(|TypeName(s)| s),
        object_id: filter.object_id.map(|ObjectId(n)| n),
        kinds: filter
            .kinds
            .into_iter()
            .map(|k| match k {
                ChangeKind::Create => WireChangeKind::Create,
                ChangeKind::Update => WireChangeKind::Update,
                ChangeKind::Delete => WireChangeKind::Delete,
            })
            .collect(),
        exclude_origin: filter.exclude_origin,
    }
}

/// Wire notification -> core change. `fields` is forwarded verbatim as a JSON
/// object, exactly as the embedded adapter forwards the engine's change event.
pub(crate) fn from_notification(n: ChangeNotification) -> Change {
    Change {
        version: n.version,
        kind: match n.kind {
            WireChangeKind::Create => ChangeKind::Create,
            WireChangeKind::Update => ChangeKind::Update,
            WireChangeKind::Delete => ChangeKind::Delete,
        },
        type_name: TypeName(n.type_name),
        object_id: ObjectId(n.id),
        fields: n
            .fields
            .map(|m| serde_json::Value::Object(m.into_iter().collect())),
        origin: n.origin,
    }
}
