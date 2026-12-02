//! The conformance suite against the embedded adapter, plus the embedded
//! store's own pins (a top-level JSON null round-trips).
//!
//! Vector search has no embedded case: the embedded store does not embed new
//! content yet. The pinned rhypedb has the hook for it
//! (`Database::attach_vectorizer`, rhypedb#69: the engine enqueues an embedding
//! job on every committed write), but the store does not attach its vectorizer:
//! with no ONNX runtime loadable, the embed worker deadlocks re-entrantly inside
//! ort (rhypedb#70), and there is no way yet to tell whether one is loadable
//! without calling into ort. Real vector search is covered against the server
//! in `remote.rs`.

use std::sync::Arc;

use ferropress_store_conformance::cases::{crud, feed, filter, links, origin, ports};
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
    links::same_target_relations_link_by_field,
    links::inverse_fields_are_not_linkable,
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
