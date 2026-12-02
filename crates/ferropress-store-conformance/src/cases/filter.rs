//! Single-predicate filters: every comparison operator, string equality, and
//! `limit`.

use ferropress_core::query::{Compare, FilterSpec};
use ferropress_core::store::RhypeStore;
use ferropress_core::value::{ObjectId, TypeName, Value};
use ferropress_core::{PAGE_TYPE, POST_TYPE};

use crate::{fields, s};

async fn ids(store: &dyn RhypeStore, spec: FilterSpec) -> Vec<ObjectId> {
    let mut out: Vec<ObjectId> = store
        .filter(spec)
        .await
        .expect("filter")
        .into_iter()
        .map(|o| o.id)
        .collect();
    out.sort();
    out
}

fn order_spec(op: Compare, n: i32) -> FilterSpec {
    FilterSpec {
        type_name: TypeName::from(PAGE_TYPE),
        field: "menu_order".to_owned(),
        op,
        value: Value::I32(n),
        limit: None,
    }
}

/// `==`, `!=`, `<`, `<=`, `>`, `>=` over an indexed `i32`.
pub async fn comparison_operators(store: &dyn RhypeStore) {
    let page = TypeName::from(PAGE_TYPE);
    let mut by_order = Vec::new();
    for n in [1, 2, 3] {
        let id = store
            .create(
                &page,
                fields([("slug", s(&format!("p{n}"))), ("menu_order", Value::I32(n))]),
            )
            .await
            .expect("page");
        by_order.push(id);
    }
    let [one, two, three] = [by_order[0], by_order[1], by_order[2]];
    let sorted = |mut v: Vec<ObjectId>| {
        v.sort();
        v
    };
    assert_eq!(ids(store, order_spec(Compare::Eq, 2)).await, vec![two]);
    assert_eq!(
        ids(store, order_spec(Compare::Ne, 2)).await,
        sorted(vec![one, three])
    );
    assert_eq!(ids(store, order_spec(Compare::Lt, 2)).await, vec![one]);
    assert_eq!(
        ids(store, order_spec(Compare::Le, 2)).await,
        sorted(vec![one, two])
    );
    assert_eq!(ids(store, order_spec(Compare::Gt, 2)).await, vec![three]);
    assert_eq!(
        ids(store, order_spec(Compare::Ge, 2)).await,
        sorted(vec![two, three])
    );
}

/// String equality (with characters that need escaping) and `limit`.
pub async fn string_equality_and_limit(store: &dyn RhypeStore) {
    let post = TypeName::from(POST_TYPE);
    let tricky = "say \"hi\" \\ bye";
    let hit = store
        .create(
            &post,
            fields([("slug", s(tricky)), ("status", s("published"))]),
        )
        .await
        .expect("post");
    for n in 0..3 {
        store
            .create(
                &post,
                fields([
                    ("slug", s(&format!("other-{n}"))),
                    ("status", s("published")),
                ]),
            )
            .await
            .expect("post");
    }
    let by_slug = FilterSpec {
        type_name: post.clone(),
        field: "slug".to_owned(),
        op: Compare::Eq,
        value: s(tricky),
        limit: None,
    };
    assert_eq!(ids(store, by_slug).await, vec![hit]);

    let limited = FilterSpec {
        type_name: post,
        field: "status".to_owned(),
        op: Compare::Eq,
        value: s("published"),
        limit: Some(2),
    };
    assert_eq!(ids(store, limited).await.len(), 2);
}
