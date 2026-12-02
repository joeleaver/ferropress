//! Relations: link, unlink, traversal (`get_links`, `get_links_many`),
//! including relations whose source type has several relations to the same
//! target type (`Page.parent` beside `Page.children`), and the refusal to link
//! through a virtual `@inverse` field.

use ferropress_core::error::CoreError;
use ferropress_core::query::Edge;
use ferropress_core::store::RhypeStore;
use ferropress_core::value::{FieldMap, ObjectId, TypeName, Value};
use ferropress_core::{MENU_ITEM_TYPE, PAGE_TYPE, POST_TYPE, TAXONOMY_TYPE, TERM_TYPE};

use crate::{fields, s};

fn edge(type_name: &str, id: ObjectId, field: &str) -> Edge {
    Edge {
        type_name: TypeName::from(type_name),
        id,
        field: field.to_owned(),
    }
}

async fn term(store: &dyn RhypeStore, slug: &str) -> ObjectId {
    store
        .create(&TypeName::from(TERM_TYPE), fields([("slug", s(slug))]))
        .await
        .expect("term")
}

/// To-many link/unlink with targets returned sorted by id, idempotent re-link,
/// and the batched form grouping per source in input order.
pub async fn to_many_links_and_traversal(store: &dyn RhypeStore) {
    let post_t = TypeName::from(POST_TYPE);
    let p1 = store
        .create(&post_t, fields([("slug", s("p1"))]))
        .await
        .expect("p1");
    let p2 = store
        .create(&post_t, fields([("slug", s("p2"))]))
        .await
        .expect("p2");
    let (a, b, c) = (
        term(store, "a").await,
        term(store, "b").await,
        term(store, "c").await,
    );

    for t in [c, a, b] {
        store
            .link(&edge(POST_TYPE, p1, "terms"), t, FieldMap::new())
            .await
            .expect("link");
    }
    store
        .link(&edge(POST_TYPE, p2, "terms"), b, FieldMap::new())
        .await
        .expect("link p2");

    let targets: Vec<ObjectId> = store
        .get_links(&edge(POST_TYPE, p1, "terms"))
        .await
        .expect("get_links")
        .into_iter()
        .map(|(id, edge_fields)| {
            assert!(edge_fields.is_empty(), "the schema declares no edge fields");
            id
        })
        .collect();
    let mut want = vec![a, b, c];
    want.sort();
    assert_eq!(targets, want);

    store
        .unlink(&edge(POST_TYPE, p1, "terms"), b)
        .await
        .expect("unlink");
    let groups = store
        .get_links_many(&post_t, &[p2, p1], "terms")
        .await
        .expect("get_links_many");
    let mut p1_left = vec![a, c];
    p1_left.sort();
    assert_eq!(groups, vec![vec![b], p1_left]);
}

/// A to-one relation reads back its single target; a missing source object
/// has no links (not an error).
pub async fn to_one_link_and_missing_source(store: &dyn RhypeStore) {
    let tax = store
        .create(
            &TypeName::from(TAXONOMY_TYPE),
            fields([("key", s("topic"))]),
        )
        .await
        .expect("taxonomy");
    let t = term(store, "rust").await;
    store
        .link(&edge(TERM_TYPE, t, "taxonomy"), tax, FieldMap::new())
        .await
        .expect("link");
    let links = store
        .get_links(&edge(TERM_TYPE, t, "taxonomy"))
        .await
        .expect("get_links");
    assert_eq!(
        links.into_iter().map(|(id, _)| id).collect::<Vec<_>>(),
        vec![tax]
    );

    let none = store
        .get_links(&edge(TERM_TYPE, ObjectId(9_999_999), "taxonomy"))
        .await
        .expect("missing source");
    assert!(none.is_empty());
}

/// A link's edge fields are validated against the relation's declared ones
/// before anything is written: an undeclared edge field fails with the
/// engine's `field not found` on `Type.relation`, and no link is made. (The
/// canonical schema declares no edge fields, so every edge field is
/// undeclared; the remote adapter's per-variant `TypeMismatch` check is
/// unit-tested.)
pub async fn undeclared_edge_field_is_refused(store: &dyn RhypeStore) {
    let post = store
        .create(&TypeName::from(POST_TYPE), fields([("slug", s("edged"))]))
        .await
        .expect("post");
    let t = term(store, "edged-term").await;
    let from = edge(POST_TYPE, post, "terms");
    match store
        .link(&from, t, fields([("weight", Value::F32(0.5))]))
        .await
    {
        Err(CoreError::Store(msg)) => {
            assert_eq!(msg, "field not found: 'weight' on type 'Post.terms'");
        }
        other => panic!("expected the engine's field-not-found error, got {other:?}"),
    }
    let links = store.get_links(&from).await.expect("get_links");
    assert!(links.is_empty(), "a refused link must not be made");
}

/// The targets of `type_name.field` on `id`, ids only.
async fn targets(
    store: &dyn RhypeStore,
    type_name: &str,
    id: ObjectId,
    field: &str,
) -> Vec<ObjectId> {
    store
        .get_links(&edge(type_name, id, field))
        .await
        .expect("get_links")
        .into_iter()
        .map(|(target, _)| target)
        .collect()
}

/// Nest `child` under `parent` through `type_name.parent`, read it back from
/// both sides (the forward `parent` and the `children` inverse), then unnest.
async fn nest_and_unnest(
    store: &dyn RhypeStore,
    type_name: &str,
    parent: ObjectId,
    child: ObjectId,
) {
    store
        .link(&edge(type_name, child, "parent"), parent, FieldMap::new())
        .await
        .expect("link parent");
    assert_eq!(
        targets(store, type_name, child, "parent").await,
        vec![parent]
    );
    assert_eq!(
        targets(store, type_name, parent, "children").await,
        vec![child]
    );
    assert!(targets(store, type_name, parent, "parent").await.is_empty());

    store
        .unlink(&edge(type_name, child, "parent"), parent)
        .await
        .expect("unlink parent");
    assert!(targets(store, type_name, child, "parent").await.is_empty());
    assert!(
        targets(store, type_name, parent, "children")
            .await
            .is_empty()
    );
}

/// `Page.parent` and `MenuItem.parent` are each one of two relations from
/// their type to itself (the other is the `children` inverse); a link names
/// its field, so both nest and unnest through `parent`.
pub async fn same_target_relations_link_by_field(store: &dyn RhypeStore) {
    let page_t = TypeName::from(PAGE_TYPE);
    let parent = store
        .create(&page_t, fields([("slug", s("parent"))]))
        .await
        .expect("parent page");
    let child = store
        .create(&page_t, fields([("slug", s("child"))]))
        .await
        .expect("child page");
    nest_and_unnest(store, PAGE_TYPE, parent, child).await;

    let item_t = TypeName::from(MENU_ITEM_TYPE);
    let top = store
        .create(&item_t, fields([("label", s("Top"))]))
        .await
        .expect("top item");
    let sub = store
        .create(&item_t, fields([("label", s("Sub"))]))
        .await
        .expect("sub item");
    nest_and_unnest(store, MENU_ITEM_TYPE, top, sub).await;
}

/// A virtual `@inverse` field has no edges of its own: linking or unlinking
/// through it is refused by the engine (on either adapter, with its message),
/// and nothing is linked.
pub async fn inverse_fields_are_not_linkable(store: &dyn RhypeStore) {
    let page_t = TypeName::from(PAGE_TYPE);
    let parent = store
        .create(&page_t, fields([("slug", s("inv-parent"))]))
        .await
        .expect("parent page");
    let child = store
        .create(&page_t, fields([("slug", s("inv-child"))]))
        .await
        .expect("child page");
    let refused = |what: &str, got: Result<(), CoreError>| match got {
        Err(CoreError::Store(msg)) => assert!(
            msg.contains("Page.children is the @inverse of Page.parent"),
            "{what}: {msg}"
        ),
        other => panic!("{what}: expected the engine's @inverse refusal, got {other:?}"),
    };
    refused(
        "link",
        store
            .link(&edge(PAGE_TYPE, parent, "children"), child, FieldMap::new())
            .await,
    );
    refused(
        "unlink",
        store
            .unlink(&edge(PAGE_TYPE, parent, "children"), child)
            .await,
    );
    assert!(
        targets(store, PAGE_TYPE, parent, "children")
            .await
            .is_empty()
    );
    assert!(targets(store, PAGE_TYPE, child, "parent").await.is_empty());
}
