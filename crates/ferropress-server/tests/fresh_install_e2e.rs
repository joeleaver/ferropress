//! The fresh-install path, driven through the real `ferropress-server` binary:
//! `create-user` on an empty data dir, then `serve`, then the admin API. A fresh
//! install must have the default Categories and Tags taxonomies with no other
//! tool run (no `ferropress-schema migrate`), and a later start must not bring
//! back a default the owner deleted.
//!
//! This pins the composition root's boot sequence itself: drop the
//! provisioning call from `serve` and the first assertion fails. The seed's
//! semantics on both store adapters (idempotence, concurrent boots, re-keyed
//! defaults) are covered in `ferropress-store-conformance`.

mod common;

use std::path::Path;

use common::{Server, create_user};
use ferropress_core::TAXONOMY_TYPE;
use ferropress_core::store::RhypeStore;
use ferropress_core::value::{TypeName, Value};
use ferropress_store_embedded::EmbeddedStore;

const USERNAME: &str = "owner";
const PASSWORD: &str = "fresh-install-e2e-password";

/// The taxonomy keys the admin's Categories screen is built from, sorted.
fn taxonomy_keys(server: &Server) -> Vec<String> {
    let cookie = server.login(USERNAME, PASSWORD).expect("log in");
    let (status, text) = server.get("/admin/api/taxonomies", &cookie);
    assert_eq!(status, 200, "list taxonomies: {text}");
    let list: Vec<serde_json::Value> = serde_json::from_str(&text).expect("taxonomy JSON");
    list.iter()
        .map(|t| t["key"].as_str().expect("a string key").to_owned())
        .collect()
}

/// Delete the taxonomy keyed `key` straight in the (stopped) server's store,
/// as the owner removing a default would.
async fn delete_taxonomy(data_dir: &Path, key: &str) {
    let store = EmbeddedStore::open(data_dir).expect("open the stopped server's store");
    let taxonomy = TypeName::from(TAXONOMY_TYPE);
    let row = store
        .scan(&taxonomy)
        .await
        .expect("scan taxonomies")
        .into_iter()
        .find(|row| row.get("key") == Some(&Value::String(key.to_owned())))
        .unwrap_or_else(|| panic!("no taxonomy keyed {key:?}"));
    store.delete(&taxonomy, row.id).await.expect("delete");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn fresh_install_has_default_taxonomies_and_a_deleted_one_stays_gone() {
    let work = tempfile::tempdir().expect("tempdir");
    create_user(work.path(), USERNAME, PASSWORD);

    // First start on the fresh store: both defaults exist.
    let server = Server::start(work.path());
    assert_eq!(taxonomy_keys(&server), ["category", "tag"]);
    drop(server);

    // A restart neither duplicates them nor needs anything else.
    let server = Server::start(work.path());
    assert_eq!(taxonomy_keys(&server), ["category", "tag"]);
    drop(server);

    // The owner deletes Categories; the next start leaves it deleted.
    delete_taxonomy(&work.path().join("db"), "category").await;
    let server = Server::start(work.path());
    assert_eq!(taxonomy_keys(&server), ["tag"]);
}
