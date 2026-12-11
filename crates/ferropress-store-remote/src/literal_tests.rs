use super::*;

#[test]
fn string_literals_escape_only_backslash_and_quote() {
    assert_eq!(string_lit("plain"), r#""plain""#);
    assert_eq!(string_lit(r#"say "hi""#), r#""say \"hi\"""#);
    assert_eq!(string_lit(r"C:\dir"), r#""C:\\dir""#);
    // A literal backslash-n stays two characters: the backslash is escaped, so
    // the parser cannot read it as a newline escape.
    assert_eq!(string_lit(r"a\nb"), r#""a\\nb""#);
    // A real newline / tab / CR goes through raw (legal inside a literal).
    assert_eq!(string_lit("a\nb\tc\rd"), "\"a\nb\tc\rd\"");
    // Unicode passes through untouched.
    assert_eq!(string_lit("héllo — 日本 🦀"), "\"héllo — 日本 🦀\"");
    // Trailing backslash cannot swallow the closing quote.
    assert_eq!(string_lit("end\\"), r#""end\\""#);
    // An injection attempt stays inside the literal.
    assert_eq!(string_lit(r#"x"}).delete() //"#), r#""x\"}).delete() //""#);
}

#[test]
fn identifiers_are_validated_not_escaped() {
    assert_eq!(ident("Post").expect("ok"), "Post");
    assert_eq!(ident("_a1").expect("ok"), "_a1");
    for bad in ["", "1abc", "a-b", "a b", "a.b", "a\"b", "é", "a)"] {
        assert!(
            matches!(ident(bad), Err(CoreError::Store(_))),
            "{bad:?} must be refused"
        );
    }
}

#[test]
fn numbers_and_unrepresentable_values() {
    assert_eq!(value_lit(&Value::U32(7)).expect("ok"), "7");
    assert_eq!(
        value_lit(&Value::I64(i64::MIN)).expect("ok"),
        i64::MIN.to_string()
    );
    assert_eq!(
        value_lit(&Value::U64(i64::MAX as u64)).expect("ok"),
        i64::MAX.to_string()
    );
    assert!(matches!(
        value_lit(&Value::U64(u64::MAX)),
        Err(CoreError::Store(_))
    ));
    assert_eq!(value_lit(&Value::F64(1.0)).expect("ok"), "1.0");
    assert_eq!(value_lit(&Value::F64(-2.5e-7)).expect("ok"), "-2.5e-7");
    assert_eq!(value_lit(&Value::F64(1e300)).expect("ok"), "1e300");
    // f32 widens exactly; the server narrows it back to the same f32.
    let lit = value_lit(&Value::F32(0.1)).expect("ok");
    assert_eq!(lit.parse::<f64>().expect("parse") as f32, 0.1f32);
    for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert!(matches!(
            value_lit(&Value::F64(bad)),
            Err(CoreError::Store(_))
        ));
    }
    assert_eq!(id_lit(42), "42");
    // The grammar reads ids as u64, so ids above `i64::MAX` are expressible.
    assert_eq!(id_lit(u64::MAX), "18446744073709551615");
}

#[test]
fn datetime_bytes_json_encodings() {
    assert_eq!(
        value_lit(&Value::DateTime(1_700_000_000_123)).expect("ok"),
        r#""2023-11-14T22:13:20.123Z""#
    );
    assert!(matches!(
        value_lit(&Value::DateTime(i64::MAX)),
        Err(CoreError::Store(_))
    ));
    assert_eq!(
        value_lit(&Value::Bytes(vec![0, 1, 2, 255])).expect("ok"),
        r#""AAEC/w==""#
    );
    assert_eq!(
        value_lit(&Value::Json(
            serde_json::json!({"a": "q\"uote\\", "n": [1, 2.5, null]})
        ))
        .expect("ok"),
        r#"{"a":"q\"uote\\","n":[1,2.5,null]}"#
    );
    assert_eq!(
        value_lit(&Value::Json(serde_json::json!("s\"x"))).expect("ok"),
        r#""s\"x""#
    );
    assert_eq!(
        value_lit(&Value::Json(serde_json::json!(3))).expect("ok"),
        "3"
    );
    assert_eq!(
        value_lit(&Value::Json(serde_json::json!(true))).expect("ok"),
        "true"
    );
    assert!(matches!(
        value_lit(&Value::Json(serde_json::json!(u64::MAX))),
        Err(CoreError::Store(_))
    ));
    // A top-level JSON null has no literal (`null` would clear the field).
    assert!(matches!(
        value_lit(&Value::Json(serde_json::Value::Null)),
        Err(CoreError::Store(m)) if m.contains("JSON null")
    ));
}

#[test]
fn edge_fields_mirror_the_engines_link_staging() {
    // The canonical schema declares no edge fields: every one is unknown, with
    // the engine's message naming `Type.relation`.
    assert!(matches!(
        check_edge_field("Post", "terms", "weight", &Value::F32(1.0)),
        Err(CoreError::Store(m)) if m == "field not found: 'weight' on type 'Post.terms'"
    ));
    // The per-variant check shared with object fields, as the engine's
    // `validate_edge_value` applies it to a declared edge field.
    assert!(check_scalar("w", ScalarKind::F32, &Value::Null).is_ok());
    assert!(check_scalar("w", ScalarKind::F32, &Value::F32(1.0)).is_ok());
    assert!(matches!(
        check_scalar("w", ScalarKind::F32, &Value::F64(1.0)),
        Err(CoreError::TypeMismatch { field, detail, .. })
            if field == "w" && detail == "expected F32, got f64"
    ));
}

#[test]
fn writes_mirror_the_engines_strict_type_check() {
    let detail = |r: Result<()>| match r {
        Err(CoreError::TypeMismatch { field, detail, .. }) => format!("{field}: {detail}"),
        other => panic!("expected TypeMismatch, got {other:?}"),
    };
    assert!(check_write_field("Post", "slug", &Value::String("x".into())).is_ok());
    assert!(check_write_field("Post", "slug", &Value::Null).is_ok());
    assert_eq!(
        detail(check_write_field("Post", "slug", &Value::U32(1))),
        "slug: expected String, got u32"
    );
    // u32 is NOT accepted for a u64 field (the server would coerce it; the
    // engine would not).
    assert_eq!(
        detail(check_write_field("Media", "byte_size", &Value::U32(1))),
        "byte_size: expected U64, got u32"
    );
    assert!(check_write_field("Post", "author", &Value::U64(3)).is_ok());
    assert_eq!(
        detail(check_write_field("Post", "author", &Value::I64(-1))),
        "author: expected relation target id (non-negative integer), got i64"
    );
    assert_eq!(
        detail(check_write_field(
            "Post",
            "author",
            &Value::String("3".into())
        )),
        "author: expected relation target id (integer), got String"
    );
    assert_eq!(
        detail(check_write_field("Page", "children", &Value::Null)),
        "children: expected scalar (inverse fields are virtual), got Null"
    );
    assert_eq!(
        detail(check_write_field("Post", "search", &Value::Null)),
        "search: expected scalar or relation, got Null"
    );
    assert!(matches!(
        check_write_field("Post", "nope", &Value::Null),
        Err(CoreError::Store(m)) if m == "field not found: 'nope' on type 'Post'"
    ));
    assert!(matches!(
        require_type("Nope"),
        Err(CoreError::NotFound { type_name, id: 0 }) if type_name == "Nope"
    ));
}

#[test]
fn fields_literal_is_sorted_and_validated() {
    let mut f = FieldMap::new();
    f.insert("title".into(), Value::String("T \"1\"".into()));
    f.insert("slug".into(), Value::String("s".into()));
    assert_eq!(
        fields_lit("Post", &f).expect("ok"),
        r#"{slug: "s", title: "T \"1\""}"#
    );
    assert_eq!(fields_lit("Post", &FieldMap::new()).expect("ok"), "{}");
    f.insert("bad field".into(), Value::Null);
    assert!(fields_lit("Post", &f).is_err());
}
