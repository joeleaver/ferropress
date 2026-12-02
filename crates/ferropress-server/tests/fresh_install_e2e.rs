//! The fresh-install path, driven through the real `ferropress-server` binary:
//! `create-user` on an empty data dir, then `serve`, then the admin API. A fresh
//! install must have the default Categories and Tags taxonomies with no other
//! tool run (no `ferropress-schema migrate`), and a later start must not bring
//! back a default the owner deleted.
//!
//! This pins the composition root's boot sequence itself: drop the
//! provisioning call from `serve` and the first assertion fails. The same holds
//! for the boot-time publish-date backfill (a Published post written before
//! the stamp existed is dated from its creation time), and the CLI `post`
//! command dates the post it publishes. The seed's
//! semantics on both store adapters (idempotence, concurrent boots, re-keyed
//! defaults) are covered in `ferropress-store-conformance`.

mod common;

use std::path::Path;

use common::{Server, create_user, run_cli};
use ferropress_core::publish::PUBLISHED_AT;
use ferropress_core::store::RhypeStore;
use ferropress_core::value::{FieldMap, Object, ObjectId, TypeName, Value, now_millis};
use ferropress_core::{BlockTree, POST_TYPE, TAXONOMY_TYPE};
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

/// Write a post straight into the (stopped) server's store with no
/// `published_at`, as a release before the publish-date stamp left it.
async fn seed_undated_post(data_dir: &Path, slug: &str, status: &str, created_at: i64) -> ObjectId {
    let store = EmbeddedStore::open(data_dir).expect("open the stopped server's store");
    let mut fields = FieldMap::new();
    fields.insert("slug".to_owned(), Value::String(slug.to_owned()));
    fields.insert("title".to_owned(), Value::String(slug.to_owned()));
    fields.insert("status".to_owned(), Value::String(status.to_owned()));
    fields.insert("post_type".to_owned(), Value::String("post".to_owned()));
    let tree = BlockTree::from_blocks(Vec::new());
    fields.insert(
        "block_tree".to_owned(),
        Value::Json(tree.to_json_value().expect("tree json")),
    );
    fields.insert("created_at".to_owned(), Value::DateTime(created_at));
    store
        .create(&TypeName::from(POST_TYPE), fields)
        .await
        .expect("seed post")
}

/// The stored `published_at` of a post.
fn date_of(post: &Object) -> Option<i64> {
    post.get(PUBLISHED_AT).and_then(Value::as_datetime)
}

/// Every post in the (stopped) server's store.
async fn posts(data_dir: &Path) -> Vec<Object> {
    EmbeddedStore::open(data_dir)
        .expect("open the stopped server's store")
        .scan(&TypeName::from(POST_TYPE))
        .await
        .expect("scan posts")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn serve_dates_legacy_published_posts_on_boot() {
    let work = tempfile::tempdir().expect("tempdir");
    let db = work.path().join("db");
    create_user(work.path(), "owner", "publish-date-e2e-password");
    const CREATED: i64 = 1_500_000_000_000;
    let legacy = seed_undated_post(&db, "legacy", "published", CREATED).await;
    let draft = seed_undated_post(&db, "unfinished", "draft", CREATED).await;

    let server = Server::start(work.path());
    // The live Atom feed already carries the backfilled date: `<published>` is
    // written only from `published_at` (2017-07-14T02:40:00Z is CREATED).
    let (status, atom) = server.get("/feed.atom", "");
    assert_eq!(status, 200, "{atom}");
    assert!(
        atom.contains("<published>2017-07-14T02:40:00Z</published>"),
        "the backfilled date must reach the feed:\n{atom}"
    );
    drop(server);

    let rows = posts(&db).await;
    let by_id = |id: ObjectId| rows.iter().find(|p| p.id == id).expect("post exists");
    assert_eq!(date_of(by_id(legacy)), Some(CREATED));
    assert_eq!(date_of(by_id(draft)), None, "a draft is never dated");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_cli_post_command_dates_the_post() {
    let work = tempfile::tempdir().expect("tempdir");
    let before = now_millis();
    let status = run_cli(
        work.path(),
        "post",
        &["--slug", "from-cli", "--title", "From CLI", "--body", "Hi"],
    );
    assert!(status.success(), "post failed: {status}");

    let rows = posts(&work.path().join("db")).await;
    let post = rows
        .iter()
        .find(|p| p.get("slug") == Some(&Value::String("from-cli".to_owned())))
        .expect("the CLI post exists");
    let date = date_of(post).expect("a CLI-published post is dated");
    assert!(
        date >= before,
        "dated {date}, before the command ran ({before})"
    );
}
