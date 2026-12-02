//! The conformance suite against the embedded adapter, plus the embedded
//! store's own pins (write origins, unambiguous `Page.parent` links).

use std::sync::Arc;
use std::time::Duration;

use ferropress_core::PAGE_TYPE;
use ferropress_core::plugin_caps::{ContentWriter, PLUGIN_ORIGIN};
use ferropress_core::query::{Edge, FeedEvent, SubscribeFilter};
use ferropress_core::store::RhypeStore;
use ferropress_core::value::{FieldMap, TypeName};
use ferropress_store_conformance::cases::{crud, feed, filter, links, ports};
use ferropress_store_conformance::{assert_quiet, fields, next_event, s};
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

/// Embedded only: plugin writes carry `PLUGIN_ORIGIN`, which `exclude_origin`
/// drops (the remote wire carries no origin, rhypedb#62).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn exclude_origin_drops_plugin_writes() {
    let (_dir, store) = open();
    let mut feed = store
        .subscribe(SubscribeFilter {
            type_name: Some(TypeName::from(PAGE_TYPE)),
            object_id: None,
            kinds: Vec::new(),
            exclude_origin: Some(PLUGIN_ORIGIN),
        })
        .await
        .expect("subscribe");
    let writer = Arc::clone(&store);
    tokio::task::spawn_blocking(move || writer.create_page_stub("plugin-made", "P"))
        .await
        .expect("join")
        .expect("stub");
    assert_quiet(&mut feed, Duration::from_millis(300)).await;
    let id = store
        .create(&TypeName::from(PAGE_TYPE), fields([("slug", s("by-hand"))]))
        .await
        .expect("create");
    match next_event(&mut feed).await {
        FeedEvent::Change(c) => assert_eq!(c.object_id, id),
        other => panic!("expected the untagged create, got {other:?}"),
    }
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

/// Embedded vector search embeds in process, which needs an ONNX runtime
/// library: gated behind the explicit `embedded-onnx` feature, and FAILS (does
/// not skip) when that feature is on and `ORT_DYLIB_PATH` is unset.
#[cfg(feature = "embedded-onnx")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn vector_search() {
    assert!(
        std::env::var_os("ORT_DYLIB_PATH").is_some(),
        "the embedded-onnx feature needs ORT_DYLIB_PATH pointing at libonnxruntime"
    );
    let (_dir, store) = open();
    ferropress_store_conformance::cases::vector::single_writes_are_searchable(store.as_ref()).await;
}
