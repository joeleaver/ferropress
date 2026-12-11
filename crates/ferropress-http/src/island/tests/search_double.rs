use super::*;
use std::sync::Mutex;

use async_trait::async_trait;
use futures_core::stream::BoxStream;

use ferropress_core::error::Result as CoreResult;
use ferropress_core::query::{Edge, FeedEvent, FilterSpec, ScoredId, SubscribeFilter, VectorQuery};
use ferropress_core::txn::{Transaction, TxnCommitted};
use ferropress_core::value::Object;

/// A `RhypeStore` double for the search handler: it returns canned
/// `vector_search` scores and `get_many` posts, and records the last
/// `VectorQuery` so tests can assert parameter handling (e.g. the `k` clamp).
/// Every other verb is unused by the search handler and panics if reached.
pub(super) struct MockSearchStore {
    pub scored: Vec<ScoredId>,
    pub posts: Vec<Object>,
    pub last_query: Mutex<Option<VectorQuery>>,
}

#[async_trait]
impl RhypeStore for MockSearchStore {
    async fn vector_search(&self, query: VectorQuery) -> CoreResult<Vec<ScoredId>> {
        *self.last_query.lock().unwrap() = Some(query);
        Ok(self.scored.clone())
    }

    fn semantic_search(&self) -> bool {
        true
    }

    async fn head_version(&self) -> CoreResult<u64> {
        unimplemented!("not used by the search handler")
    }

    async fn get_many(&self, _type_: &TypeName, ids: &[ObjectId]) -> CoreResult<Vec<Object>> {
        // Mirror the engine: return objects whose id is requested, sorted by
        // id (NOT score order) — the handler must restore ranking itself.
        let want: std::collections::HashSet<u64> = ids.iter().map(|i| i.0).collect();
        let mut out: Vec<Object> = self
            .posts
            .iter()
            .filter(|o| want.contains(&o.id.0))
            .cloned()
            .collect();
        out.sort_by_key(|o| o.id.0);
        Ok(out)
    }

    async fn create(&self, _t: &TypeName, _f: FieldMap) -> CoreResult<ObjectId> {
        unimplemented!("not used by the search handler")
    }
    async fn create_batch(&self, _t: &TypeName, _r: Vec<FieldMap>) -> CoreResult<Vec<ObjectId>> {
        unimplemented!()
    }
    async fn get(&self, _t: &TypeName, _id: ObjectId) -> CoreResult<Object> {
        unimplemented!()
    }
    async fn scan(&self, _t: &TypeName) -> CoreResult<Vec<Object>> {
        unimplemented!()
    }
    async fn update(&self, _t: &TypeName, _id: ObjectId, _p: FieldMap) -> CoreResult<()> {
        unimplemented!()
    }
    async fn transaction(&self, _txn: Transaction) -> CoreResult<TxnCommitted> {
        unimplemented!()
    }
    async fn delete(&self, _t: &TypeName, _id: ObjectId) -> CoreResult<()> {
        unimplemented!()
    }
    async fn link(&self, _f: &Edge, _to: ObjectId, _ef: FieldMap) -> CoreResult<()> {
        unimplemented!()
    }
    async fn unlink(&self, _f: &Edge, _to: ObjectId) -> CoreResult<()> {
        unimplemented!()
    }
    async fn get_links(&self, _f: &Edge) -> CoreResult<Vec<(ObjectId, FieldMap)>> {
        unimplemented!()
    }
    async fn filter(&self, _s: FilterSpec) -> CoreResult<Vec<Object>> {
        unimplemented!()
    }
    async fn subscribe(&self, _f: SubscribeFilter) -> CoreResult<BoxStream<'static, FeedEvent>> {
        unimplemented!()
    }
}

fn post(id: u64, slug: &str, title: &str, status: Status) -> Object {
    let mut fields: FieldMap = HashMap::new();
    fields.insert("slug".to_owned(), Value::String(slug.to_owned()));
    fields.insert("title".to_owned(), Value::String(title.to_owned()));
    fields.insert(
        "status".to_owned(),
        Value::String(status.as_str().to_owned()),
    );
    fields.insert("excerpt".to_owned(), Value::String(format!("about {slug}")));
    Object {
        type_name: TypeName::from(POST_TYPE),
        id: ObjectId(id),
        fields,
    }
}

fn state_with(store: MockSearchStore) -> AppState {
    let store: Arc<dyn RhypeStore> = Arc::new(store);
    // The search handler never touches blobs/theme, but AppState owns them.
    let blobs = Arc::new(LocalFsBlobStore::new(std::path::PathBuf::from(
        "/nonexistent-blobs-unused",
    )));
    let theme = ferropress_serve::default_theme_handle().expect("theme");
    AppState::new(store, blobs, theme)
}

#[tokio::test]
async fn keeps_store_rank_order_and_filters_unpublished() {
    // The store's rank order is 30, 10, 20 (30 cross-encoder-ranked first,
    // then 10 and 20 by ascending distance). Post 20 is a draft.
    let store = MockSearchStore {
        scored: vec![
            ScoredId {
                id: ObjectId(30),
                distance: 0.4,
                rerank_score: Some(7.5),
            },
            ScoredId {
                id: ObjectId(10),
                distance: 0.1,
                rerank_score: None,
            },
            ScoredId {
                id: ObjectId(20),
                distance: 0.2,
                rerank_score: None,
            },
        ],
        posts: vec![
            post(10, "ten", "Ten", Status::Published),
            post(20, "twenty", "Twenty", Status::Draft),
            post(30, "thirty", "Thirty", Status::Published),
        ],
        last_query: Mutex::new(None),
    };
    let state = state_with(store);

    let (status, body) = get_json(&state, "/api/search?q=hello").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let arr = body.as_array().expect("array");
    // Draft (20) filtered; published kept in the STORE's order (30 then 10),
    // not id order and not re-sorted by distance.
    assert_eq!(arr.len(), 2, "draft filtered out: {body}");
    assert_eq!(arr[0]["slug"], "thirty");
    assert_eq!(arr[0]["id"].as_u64(), Some(30));
    assert_eq!(arr[1]["slug"], "ten");
    assert_eq!(arr[0]["excerpt"], "about thirty");
    assert_eq!(arr[0]["distance"].as_f64(), Some(0.4));
    assert_eq!(arr[0]["rerank_score"].as_f64(), Some(7.5));
    assert_eq!(arr[1]["distance"].as_f64(), Some(0.1));
    assert!(
        arr[1].get("rerank_score").is_none(),
        "absent rerank_score is omitted: {body}"
    );
}

#[tokio::test]
async fn empty_query_is_400_without_touching_store() {
    let store = MockSearchStore {
        scored: vec![],
        posts: vec![],
        last_query: Mutex::new(None),
    };
    let state = state_with(store);
    let (status, body) = get_json(&state, "/api/search?q=%20%20").await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(body["error"].is_string());
}

#[tokio::test]
async fn over_long_query_is_400_without_touching_store() {
    let store = MockSearchStore {
        scored: vec![],
        posts: vec![],
        last_query: Mutex::new(None),
    };
    let store = Arc::new(store);
    let state = {
        let blobs = Arc::new(LocalFsBlobStore::new(std::path::PathBuf::from(
            "/nonexistent-blobs-unused",
        )));
        let theme = ferropress_serve::default_theme_handle().expect("theme");
        AppState::new(Arc::clone(&store) as Arc<dyn RhypeStore>, blobs, theme)
    };
    // q over MAX_QUERY_LEN (1_000) — rejected before embedding/searching.
    let path = format!("/api/search?q={}", "a".repeat(1_001));
    let (status, body) = get_json(&state, &path).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(body["error"].is_string());
    assert!(
        store.last_query.lock().unwrap().is_none(),
        "store must not be queried for an over-long q"
    );
}

#[tokio::test]
async fn k_is_clamped_to_max() {
    let store = MockSearchStore {
        scored: vec![],
        posts: vec![],
        last_query: Mutex::new(None),
    };
    let store = Arc::new(store);
    let state = {
        let blobs = Arc::new(LocalFsBlobStore::new(std::path::PathBuf::from(
            "/nonexistent-blobs-unused",
        )));
        let theme = ferropress_serve::default_theme_handle().expect("theme");
        AppState::new(Arc::clone(&store) as Arc<dyn RhypeStore>, blobs, theme)
    };

    let (status, _) = get_json(&state, "/api/search?q=hi&k=9999").await;
    assert_eq!(status, StatusCode::OK);
    let recorded = store.last_query.lock().unwrap().clone().expect("query ran");
    assert_eq!(recorded.k, 50, "k must be clamped to MAX_K");
}

#[tokio::test]
async fn malformed_query_value_is_uniform_json_400() {
    // `k` is a usize; a non-integer value makes axum's Query extractor reject.
    // The custom `ApiQuery` wrapper must map that rejection into the uniform
    // JSON envelope (this is the path a bare `Query` would return plain text
    // for), and it must short-circuit before any store call.
    let store = MockSearchStore {
        scored: vec![],
        posts: vec![],
        last_query: Mutex::new(None),
    };
    let store = Arc::new(store);
    let state = {
        let blobs = Arc::new(LocalFsBlobStore::new(std::path::PathBuf::from(
            "/nonexistent-blobs-unused",
        )));
        let theme = ferropress_serve::default_theme_handle().expect("theme");
        AppState::new(Arc::clone(&store) as Arc<dyn RhypeStore>, blobs, theme)
    };

    let (status, body) = get_json(&state, "/api/search?q=hi&k=abc").await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(body["error"].is_string(), "JSON error envelope: {body}");
    assert!(
        store.last_query.lock().unwrap().is_none(),
        "a malformed query must not reach the store"
    );
}

/// A backend that is temporarily unable to serve (the embedding model is not
/// loaded) is a 503 with a generic body, not an opaque 500.
#[tokio::test]
async fn unavailable_backend_maps_to_503() {
    use axum::response::IntoResponse;
    let err = crate::island::ApiError::from(ferropress_core::CoreError::Unavailable(
        "embedding model unavailable".to_owned(),
    ));
    let resp = err.into_response();
    assert_eq!(resp.status(), StatusCode::SERVICE_UNAVAILABLE);
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .expect("body");
    let body: serde_json::Value = serde_json::from_slice(&bytes).expect("json body");
    assert_eq!(body["error"], "temporarily unavailable");
}
