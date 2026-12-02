//! The conformance suite against the embedded adapter, plus the embedded
//! store's own pins (a top-level JSON null round-trips).
//!
//! Vector search has no embedded case: the embedded store does not embed new
//! content yet. Nothing enqueues `@vectorize` work for its writes at the pinned
//! rhypedb rev (`Database::attach_vectorizer`, rhypedb#69), and enqueueing in
//! the adapter must wait until it can tell whether an ONNX runtime is loadable
//! without calling into ort, which deadlocks when it is not. Real vector search
//! is covered against the server in `remote.rs`.

use std::sync::Arc;

use ferropress_core::PAGE_TYPE;
use ferropress_core::query::Edge;
use ferropress_core::store::RhypeStore;
use ferropress_core::value::{FieldMap, TypeName};
use ferropress_store_conformance::cases::{crud, feed, filter, links, origin, ports};
use ferropress_store_conformance::{fields, s};
use ferropress_store_embedded::EmbeddedStore;

fn open() -> (tempfile::TempDir, Arc<EmbeddedStore>) {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = EmbeddedStore::open(dir.path()).expect("open the embedded store");
    (dir, Arc::new(store))
}

/// One `#[tokio::test]` per shared case, each on a fresh store.
macro_rules! shared_cases {
    ($($module:ident :: $case:ident),* $(,)?) => {
        $(
            #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
            async fn $case() {
                let (_dir, store) = open();
                $module::$case(store.as_ref()).await;
            }
        )*
    };
}

shared_cases!(
    crud::create_get_update_round_trip,
    crud::missing_objects_are_not_found,
    crud::unknown_type_is_not_found,
    crud::batches_get_many_and_scan,
    crud::unique_violation,
    crud::type_mismatch,
    links::undeclared_edge_field_is_refused,
    crud::seed_twice_leaves_one_copy,
    links::to_many_links_and_traversal,
    links::to_one_link_and_missing_source,
    filter::comparison_operators,
    filter::string_equality_and_limit,
    feed::create_update_delete_events,
    feed::kind_filter,
    feed::exclude_origin_keeps_untagged_writes,
);

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn sync_plugin_ports() {
    let (_dir, store) = open();
    let published = ports::seed(store.as_ref()).await;
    let sync = Arc::clone(&store);
    let stub = tokio::task::spawn_blocking(move || {
        ports::content_reader(sync.as_ref(), published);
        ports::plugin_settings(sync.as_ref());
        ports::content_writer(sync.as_ref())
    })
    .await
    .expect("sync cases");
    ports::content_writer_effects(store.as_ref(), stub).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn plugin_writes_carry_their_origin() {
    let (_dir, store) = open();
    origin::plugin_writes_carry_their_origin(store).await;
}

/// The embedded engine stores a top-level JSON null as such.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn json_null_round_trips() {
    let (_dir, store) = open();
    let got = crud::json_null_write(store.as_ref()).await;
    assert_eq!(
        got.expect("write"),
        ferropress_core::value::Value::Json(serde_json::Value::Null)
    );
}

/// Embedded only: `Page.parent` links (the engine names the relation field);
/// on remote this is the rhypedb#68 gap.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn page_parent_links() {
    let (_dir, store) = open();
    let page = TypeName::from(PAGE_TYPE);
    let parent = store
        .create(&page, fields([("slug", s("parent"))]))
        .await
        .expect("parent");
    let child = store
        .create(&page, fields([("slug", s("child"))]))
        .await
        .expect("child");
    let edge = Edge {
        type_name: page,
        id: child,
        field: "parent".to_owned(),
    };
    store
        .link(&edge, parent, FieldMap::new())
        .await
        .expect("link");
    let links = store.get_links(&edge).await.expect("get_links");
    assert_eq!(
        links.into_iter().map(|(id, _)| id).collect::<Vec<_>>(),
        vec![parent]
    );
}
