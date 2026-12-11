use ferropress_core::query::{Compare, FilterSpec, VectorQuery};
use ferropress_core::value::{FieldMap, TypeName, Value};

use super::*;

fn spec(value: Value, op: Compare, limit: Option<usize>) -> FilterSpec {
    FilterSpec {
        type_name: TypeName::from("Post"),
        field: "slug".to_owned(),
        op,
        value,
        limit,
    }
}

#[test]
fn simple_shapes() {
    assert_eq!(get("Post", 5).expect("ok"), "Post.get(5)");
    assert_eq!(scan("Post").expect("ok"), "Post");
    assert_eq!(
        get_many("Post", &[3, 1, 3]).expect("ok"),
        "Post.get_many([3, 1, 3])"
    );
    assert_eq!(get_many("Post", &[]).expect("ok"), "Post.get_many([])");
    // Ids span the full u64 range: one above `i64::MAX` is sent as is (and
    // read back as missing, as the embedded store skips it).
    assert_eq!(
        get_many("Post", &[1, u64::MAX]).expect("ok"),
        "Post.get_many([1, 18446744073709551615])"
    );
    assert_eq!(
        get("Post", u64::MAX).expect("ok"),
        "Post.get(18446744073709551615)"
    );
    assert_eq!(delete("Post", 5).expect("ok"), "Post.get(5).delete()");
    assert_eq!(
        traverse("Post", 5, "terms").expect("ok"),
        "Post.get(5).terms"
    );
    let mut f = FieldMap::new();
    f.insert("slug".into(), Value::String("a".into()));
    assert_eq!(
        create("Post", &f).expect("ok"),
        r#"Post.create({slug: "a"})"#
    );
    assert_eq!(
        update("Post", 5, &f).expect("ok"),
        r#"Post.get(5).update({slug: "a"})"#
    );
    assert_eq!(
        create_batch("Post", &[f.clone(), f]).expect("ok"),
        r#"Post.create_batch([{slug: "a"}, {slug: "a"}])"#
    );
    assert!(get("Po st", 1).is_err());
    assert!(create("Nope", &FieldMap::new()).is_err());
}

#[test]
fn filter_escapes_and_refuses_unrepresentable_predicates() {
    assert_eq!(
        filter(&spec(Value::String("a\"b".into()), Compare::Eq, Some(1))).expect("ok"),
        r#"Post.filter(.slug == "a\"b").limit(1)"#
    );
    assert_eq!(
        filter(&spec(Value::DateTime(0), Compare::Ge, None)).expect("ok"),
        r#"Post.filter(.slug >= "1970-01-01T00:00:00Z")"#
    );
    for bad in [
        Value::Null,
        Value::Json(serde_json::json!({})),
        Value::Bytes(vec![1]),
        Value::U64(u64::MAX),
    ] {
        assert!(matches!(
            filter(&spec(bad, Compare::Eq, None)),
            Err(CoreError::Store(_))
        ));
    }
}

#[test]
fn links_name_the_relation_field() {
    assert_eq!(
        link("Post", 1, "terms", 9, &FieldMap::new()).expect("ok"),
        "Post.get(1).link(.terms, Term.get(9))"
    );
    assert_eq!(
        unlink("Post", 1, "terms", 9).expect("ok"),
        "Post.get(1).unlink(.terms, Term.get(9))"
    );
    // A source type with several relations to one target links through the
    // named one.
    assert_eq!(
        link("Page", 1, "parent", 2, &FieldMap::new()).expect("ok"),
        "Page.get(1).link(.parent, Page.get(2))"
    );
    assert_eq!(
        unlink("MenuItem", 1, "parent", 2).expect("ok"),
        "MenuItem.get(1).unlink(.parent, MenuItem.get(2))"
    );
    assert!(link("Post", 1, "slug", 2, &FieldMap::new()).is_err());
    assert!(link("Post", 1, "nope", 2, &FieldMap::new()).is_err());
    // Edge fields are validated before any text is built.
    let mut edge = FieldMap::new();
    edge.insert("weight".into(), Value::F32(0.5));
    assert!(matches!(
        link("Post", 1, "terms", 9, &edge),
        Err(CoreError::Store(m)) if m == "field not found: 'weight' on type 'Post.terms'"
    ));
}

#[test]
fn similar_maps_exact_rescore_and_refuses_restrict() {
    let mut q = VectorQuery {
        type_name: TypeName::from("Post"),
        vector_field: "search".to_owned(),
        query_text: "rust \"cms\"\n".to_owned(),
        k: 5,
        ef: 64,
        exact_rescore: false,
        restrict: None,
    };
    assert_eq!(
        similar(&q).expect("ok"),
        "Post.similar(.search, \"rust \\\"cms\\\"\n\", k: 5, ef: 64, rerank: 0)"
    );
    q.exact_rescore = true;
    assert!(
        similar(&q)
            .expect("ok")
            .ends_with("k: 5, ef: 64, rerank: 5)")
    );
    q.restrict = Some(vec![]);
    assert!(similar(&q).is_err());
}
