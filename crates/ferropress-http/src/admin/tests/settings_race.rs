//! The settings save's retry loop (`crate::admin::settings::service`), raced for real: a
//! store that runs another writer's write just before the save's first commit, so that
//! write lands between the save's reads and its commit, the window the save's guards exist
//! for. The save loses, reads again, and decides again from what is there now: it refuses a
//! theme deleted meanwhile, and it lands over a row another save created first.

use std::sync::atomic::{AtomicUsize, Ordering};

use async_trait::async_trait;
use futures_core::future::BoxFuture;
use futures_core::stream::BoxStream;
use std::sync::Mutex;

use serde_json::json;

use ferropress_core::error::Result as CoreResult;
use ferropress_core::query::{FeedEvent, FilterSpec, ScoredId, SubscribeFilter, VectorQuery};
use ferropress_core::txn::{Transaction, TxnCommitted};
use ferropress_core::value::Object;
use ferropress_render_form::DEFAULT_THEME;
use ferropress_serve::themes::live::LiveThemes;
use ferropress_serve::themes::stored::StoredThemes;

use super::harness::send;
use super::themes_api::Site;
use super::*;

/// Another writer's write, run once, through the real store.
type Interloper = Box<dyn FnOnce() -> BoxFuture<'static, ()> + Send>;

/// The real store, running [`Interloper`] just before the first transaction that passes
/// through it, and counting the transactions.
struct RacingStore {
    inner: Arc<dyn RhypeStore>,
    interloper: Mutex<Option<Interloper>>,
    transactions: AtomicUsize,
}

impl RacingStore {
    fn new(inner: Arc<dyn RhypeStore>, interloper: Interloper) -> Self {
        Self {
            inner,
            interloper: Mutex::new(Some(interloper)),
            transactions: AtomicUsize::new(0),
        }
    }
}

#[async_trait]
impl RhypeStore for RacingStore {
    async fn create(&self, type_: &TypeName, fields: FieldMap) -> CoreResult<ObjectId> {
        self.inner.create(type_, fields).await
    }
    async fn create_batch(
        &self,
        type_: &TypeName,
        rows: Vec<FieldMap>,
    ) -> CoreResult<Vec<ObjectId>> {
        self.inner.create_batch(type_, rows).await
    }
    async fn transaction(&self, txn: Transaction) -> CoreResult<TxnCommitted> {
        self.transactions.fetch_add(1, Ordering::SeqCst);
        let interloper = self.interloper.lock().unwrap().take();
        if let Some(interloper) = interloper {
            interloper().await;
        }
        self.inner.transaction(txn).await
    }
    async fn get(&self, type_: &TypeName, id: ObjectId) -> CoreResult<Object> {
        self.inner.get(type_, id).await
    }
    async fn get_many(&self, type_: &TypeName, ids: &[ObjectId]) -> CoreResult<Vec<Object>> {
        self.inner.get_many(type_, ids).await
    }
    async fn scan(&self, type_: &TypeName) -> CoreResult<Vec<Object>> {
        self.inner.scan(type_).await
    }
    async fn update(&self, type_: &TypeName, id: ObjectId, patch: FieldMap) -> CoreResult<()> {
        self.inner.update(type_, id, patch).await
    }
    async fn delete(&self, type_: &TypeName, id: ObjectId) -> CoreResult<()> {
        self.inner.delete(type_, id).await
    }
    async fn link(&self, from: &Edge, to: ObjectId, edge_fields: FieldMap) -> CoreResult<()> {
        self.inner.link(from, to, edge_fields).await
    }
    async fn unlink(&self, from: &Edge, to: ObjectId) -> CoreResult<()> {
        self.inner.unlink(from, to).await
    }
    async fn get_links(&self, from: &Edge) -> CoreResult<Vec<(ObjectId, FieldMap)>> {
        self.inner.get_links(from).await
    }
    async fn get_links_many(
        &self,
        type_: &TypeName,
        ids: &[ObjectId],
        field: &str,
    ) -> CoreResult<Vec<Vec<ObjectId>>> {
        self.inner.get_links_many(type_, ids, field).await
    }
    async fn filter(&self, spec: FilterSpec) -> CoreResult<Vec<Object>> {
        self.inner.filter(spec).await
    }
    async fn vector_search(&self, query: VectorQuery) -> CoreResult<Vec<ScoredId>> {
        self.inner.vector_search(query).await
    }
    fn semantic_search(&self) -> bool {
        self.inner.semantic_search()
    }
    async fn head_version(&self) -> ferropress_core::error::Result<u64> {
        self.inner.head_version().await
    }
    async fn subscribe(
        &self,
        filter: SubscribeFilter,
    ) -> CoreResult<BoxStream<'static, FeedEvent>> {
        self.inner.subscribe(filter).await
    }
}

/// Route `site`'s requests through a [`RacingStore`] running `interloper`.
fn race(site: &mut Site, interloper: Interloper) -> Arc<RacingStore> {
    let racing = Arc::new(RacingStore::new(site.store.clone(), interloper));
    site.state.store = racing.clone();
    racing
}

/// Fork the built-in as `press` and serve it on this instance, so the settings offer it.
async fn fork_press(site: &Site) {
    let (status, body) = site
        .call(
            "POST",
            &format!("/admin/api/themes/{DEFAULT_THEME}/fork"),
            Some(json!({"new_id": "press", "name": "Press"})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let stored = StoredThemes::new(site.state.store.clone(), site.state.blobs.clone());
    LiveThemes::new(stored, site.state.theme.clone())
        .refresh("press")
        .await
        .expect("serve the fork");
}

/// Save `values` as the site's settings.
async fn put(site: &Site, values: serde_json::Value) -> (StatusCode, serde_json::Value) {
    site.call(
        "PUT",
        "/admin/api/settings",
        Some(json!({ "values": values })),
    )
    .await
}

/// A save making a fork the site's theme, with the fork deleted (on another instance)
/// between the save's reads and its commit: the save's guard fails, it reads again, sees the
/// theme is deleted, and refuses it. Nothing of the save is written.
#[tokio::test]
async fn a_save_retried_after_its_theme_was_deleted_refuses_it() {
    let dir = tempfile::tempdir().unwrap();
    let mut site = Site::boot(dir.path()).await;
    fork_press(&site).await;
    let (_, before) = site.call("GET", "/admin/api/settings", None).await;

    // Another instance: the same store, without the racing one in front of it.
    let other = site.state.clone();
    let cookie = site.cookie.clone();
    let racing = race(
        &mut site,
        Box::new(move || {
            Box::pin(async move {
                let (status, body) =
                    send(&other, "DELETE", "/admin/api/themes/press", &cookie, None).await;
                assert_eq!(
                    status,
                    StatusCode::OK,
                    "the other instance deletes it: {body}"
                );
            })
        }),
    );
    let (status, body) = put(
        &site,
        json!({"appearance.theme": "press", "site.title": "Renamed"}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(body["field"], "appearance.theme", "{body}");
    assert!(
        body["error"].as_str().unwrap().contains("deleted"),
        "{body}"
    );
    assert_eq!(
        racing.transactions.load(Ordering::SeqCst),
        1,
        "the first attempt lost; the second was refused before committing"
    );
    let (_, after) = site.call("GET", "/admin/api/settings", None).await;
    assert_eq!(after["values"], before["values"], "nothing was written");
}

/// A save creating the site's first `appearance.theme` row, with another save creating it
/// first: the save's create loses on the unique key, it reads again, and lands as an update
/// of that row, in one more attempt.
#[tokio::test]
async fn a_save_retried_after_another_save_lands_over_it() {
    let dir = tempfile::tempdir().unwrap();
    let mut site = Site::boot(dir.path()).await;
    fork_press(&site).await;

    let store = site.store.clone();
    let racing = race(
        &mut site,
        Box::new(move || {
            Box::pin(async move {
                store
                    .create(
                        &TypeName::from(SETTING_TYPE),
                        FieldMap::from([
                            (
                                "key".to_owned(),
                                Value::String("appearance.theme".to_owned()),
                            ),
                            (
                                "value".to_owned(),
                                Value::String(format!("\"{DEFAULT_THEME}\"")),
                            ),
                            ("autoload".to_owned(), Value::Bool(true)),
                        ]),
                    )
                    .await
                    .expect("the other save creates the row");
            })
        }),
    );
    let (status, body) = put(&site, json!({"appearance.theme": "press"})).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["values"]["appearance.theme"], "press", "{body}");
    assert_eq!(racing.transactions.load(Ordering::SeqCst), 2);
    let rows: Vec<_> = site
        .store
        .scan(&TypeName::from(SETTING_TYPE))
        .await
        .unwrap()
        .into_iter()
        .filter(|row| row.get("key") == Some(&Value::String("appearance.theme".to_owned())))
        .collect();
    assert_eq!(rows.len(), 1, "one row, updated");
}
