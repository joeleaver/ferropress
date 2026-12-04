//! Encoding a port transaction for the wire. The server's behaviour (atomicity,
//! guards, conflicts) is covered against a real server by the conformance suite.

use ferropress_core::error::CoreError;
use ferropress_core::txn::{Guard, GuardValue, Transaction};
use ferropress_core::value::{FieldMap, ObjectId, Value};
use rhypedb_wire::protocol::TxnOp as WireOp;

use super::*;

fn fields(pairs: &[(&str, Value)]) -> FieldMap {
    pairs
        .iter()
        .map(|(k, v)| ((*k).to_owned(), v.clone()))
        .collect()
}

#[test]
fn values_travel_as_the_literals_query_text_uses() {
    assert_eq!(value_json(&Value::U64(7)).unwrap(), serde_json::json!(7));
    assert_eq!(value_json(&Value::F64(2.0)).unwrap().to_string(), "2.0");
    assert_eq!(
        value_json(&Value::Bytes(vec![1, 2, 3])).unwrap(),
        serde_json::json!("AQID")
    );
    assert_eq!(
        value_json(&Value::DateTime(0)).unwrap(),
        serde_json::json!(datetime_to_rfc3339(0).unwrap())
    );
    assert_eq!(
        value_json(&Value::Json(serde_json::json!({"a": [1]}))).unwrap(),
        serde_json::json!({"a": [1]})
    );
    assert_eq!(value_json(&Value::Null).unwrap(), serde_json::Value::Null);
}

#[test]
fn values_query_text_cannot_carry_are_refused() {
    assert!(matches!(
        value_json(&Value::U64(u64::MAX)),
        Err(CoreError::Store(_))
    ));
    assert!(matches!(
        value_json(&Value::F64(f64::NAN)),
        Err(CoreError::Store(_))
    ));
    assert!(matches!(
        value_json(&Value::Json(serde_json::Value::Null)),
        Err(CoreError::Store(_))
    ));
}

#[test]
fn a_guard_becomes_a_conjunction_of_equalities() {
    let g = Guard::field_eq("key", GuardValue::String("a \"b\"".into()))
        .and_eq("value", GuardValue::String("v".into()));
    assert_eq!(
        guard_predicate("Setting", &g).unwrap(),
        r#".key == "a \"b\"" && .value == "v""#
    );
}

#[test]
fn a_guard_on_an_unknown_field_or_of_the_wrong_type_is_refused() {
    let g = Guard::field_eq("nope", GuardValue::U64(1));
    assert!(matches!(
        guard_predicate("Setting", &g),
        Err(CoreError::Store(m)) if m == "field not found: 'nope' on type 'Setting'"
    ));
    let g = Guard::field_eq("key", GuardValue::U64(1));
    assert!(matches!(
        guard_predicate("Setting", &g),
        Err(CoreError::TypeMismatch { field, detail, .. })
            if field == "key" && detail == "guard expects String, got u64"
    ));
}

#[test]
fn build_keeps_the_order_and_attaches_each_guard_to_its_operation() {
    let mut tx = Transaction::new();
    tx.create("Setting", fields(&[("key", Value::String("k".into()))]))
        .update_if(
            "Setting",
            ObjectId(4),
            fields(&[("value", Value::String("v".into()))]),
            Guard::field_eq("value", GuardValue::String("old".into())),
        )
        .delete("Setting", ObjectId(5));
    let wire = build(&tx).unwrap();
    let ops = wire.ops();
    assert_eq!(ops.len(), 3);
    assert!(matches!(&ops[0], WireOp::Create { type_name, .. } if type_name == "Setting"));
    assert!(matches!(
        &ops[1],
        WireOp::Update { guard: Some(g), .. } if g == r#".value == "old""#
    ));
    assert!(matches!(&ops[2], WireOp::Delete { guard: None, .. }));
}

#[test]
fn build_validates_writes_like_the_embedded_store() {
    let mut tx = Transaction::new();
    tx.create("Setting", fields(&[("key", Value::U32(1))]));
    assert!(matches!(build(&tx), Err(CoreError::TypeMismatch { .. })));
    let mut tx = Transaction::new();
    tx.delete("Nope", ObjectId(1));
    assert!(matches!(build(&tx), Err(CoreError::NotFound { id: 0, .. })));
}

#[test]
fn a_link_names_its_relation_and_a_created_row_by_placeholder() {
    use rhypedb_wire::protocol::TxnId;

    let mut tx = Transaction::new();
    tx.create("User", fields(&[("slug", Value::String("u".into()))]));
    let rev = tx.create_row("Revision", fields(&[("title", Value::String("r".into()))]));
    tx.link("Revision", rev, "author", ObjectId(7));
    let wire = build(&tx).unwrap();
    let ops = wire.ops();
    assert_eq!(ops.len(), 3);
    // Only the create a link names is bound to a placeholder.
    assert!(matches!(&ops[0], WireOp::Create { bind: None, .. }));
    let WireOp::Create {
        bind: Some(name), ..
    } = &ops[1]
    else {
        panic!("the linked create is bound: {:?}", ops[1]);
    };
    assert!(matches!(
        &ops[2],
        WireOp::Link { type_name, id: TxnId::Ref(r), field: Some(f), target_type, target: TxnId::Id(7), .. }
            if type_name == "Revision" && r == name && f == "author" && target_type == "User"
    ));
}

#[test]
fn a_link_through_a_field_that_is_no_relation_is_refused() {
    let mut tx = Transaction::new();
    tx.link("Revision", ObjectId(1), "title", ObjectId(2));
    assert!(matches!(build(&tx), Err(CoreError::Store(m)) if m.contains("not a relation")));
}
