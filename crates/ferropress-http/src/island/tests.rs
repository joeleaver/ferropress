//! Island API integration tests.
//!
//! * **Comments** run against a REAL embedded store (no ONNX needed) driving the
//!   exact [`router`](crate::router) the server serves, via `tower`'s `oneshot`.
//!   They cover the moderation gate (approved-only listing, POST creates pending),
//!   threading (`parent_id`), and input validation.
//! * **Search** runs against a `RhypeStore` DOUBLE returning canned
//!   `vector_search` + `get_many` results, so the handler's ranking / publish-gate
//!   / DTO-mapping logic is exercised deterministically WITHOUT the runtime ONNX
//!   embedding model. The real end-to-end search path is ONNX-gated (see
//!   `island::search` module docs).

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use tower::ServiceExt; // for `oneshot`

use ferropress_core::store::RhypeStore;
use ferropress_core::value::{FieldMap, ObjectId, TypeName, Value, rfc3339_to_millis};
use ferropress_core::{
    Block, BlockKind, BlockTree, COMMENT_TYPE, CommentStatus, InlineRun, PAGE_TYPE, POST_TYPE,
    Status,
};

use ferropress_blob_localfs::LocalFsBlobStore;
use ferropress_store_embedded::EmbeddedStore;

use crate::{AppState, router};

// ---------------------------------------------------------------------------
// Shared harness
// ---------------------------------------------------------------------------

/// Boot a real embedded store + the SAME theme the composition root uses.
fn boot_state(dir: &Path) -> (Arc<dyn RhypeStore>, AppState) {
    let store: Arc<dyn RhypeStore> =
        Arc::new(EmbeddedStore::open_in_memory().expect("open in-memory store"));
    let blobs = Arc::new(LocalFsBlobStore::new(dir.join("blobs")));
    let theme = ferropress_serve::default_theme_handle().expect("default theme builds");
    let state = AppState::new(Arc::clone(&store), blobs, theme);
    (store, state)
}

/// A one-paragraph block-tree JSON value (the serve path needs a parseable
/// `block_tree`, though the comment API itself does not read it).
fn paragraph_block_tree_json() -> serde_json::Value {
    BlockTree::from_blocks(vec![Block {
        uid: "01J0000000000000000000TEST".to_owned(),
        kind: BlockKind::Paragraph {
            runs: vec![InlineRun {
                text: "Body.".to_owned(),
                marks: Vec::new(),
                href: None,
                new_window: false,
                color: None,
            }],
            align: None,
            font_size: None,
        },
        children: Vec::new(),
        style: None,
    }])
    .to_json_value()
    .expect("block tree serializes")
}

/// Seed a Post with the given slug + status. Returns its id.
async fn seed_post(store: &Arc<dyn RhypeStore>, slug: &str, status: Status) -> ObjectId {
    let mut fields: FieldMap = HashMap::new();
    fields.insert("slug".to_owned(), Value::String(slug.to_owned()));
    fields.insert(
        "status".to_owned(),
        Value::String(status.as_str().to_owned()),
    );
    fields.insert("title".to_owned(), Value::String("A Post".to_owned()));
    fields.insert("post_type".to_owned(), Value::String("post".to_owned()));
    fields.insert(
        "block_tree".to_owned(),
        Value::Json(paragraph_block_tree_json()),
    );
    store
        .create(&TypeName::from(POST_TYPE), fields)
        .await
        .expect("seed post")
}

/// Seed a Page with the given slug + status. Returns its id.
async fn seed_page(store: &Arc<dyn RhypeStore>, slug: &str, status: Status) -> ObjectId {
    let mut fields: FieldMap = HashMap::new();
    fields.insert("slug".to_owned(), Value::String(slug.to_owned()));
    // A top-level page's materialized `path` equals its slug — the nested-permalink
    // resolver keys pages on `path`, so a page fixture must carry it to be resolvable.
    fields.insert("path".to_owned(), Value::String(slug.to_owned()));
    fields.insert(
        "status".to_owned(),
        Value::String(status.as_str().to_owned()),
    );
    fields.insert("title".to_owned(), Value::String("A Page".to_owned()));
    fields.insert(
        "block_tree".to_owned(),
        Value::Json(paragraph_block_tree_json()),
    );
    store
        .create(&TypeName::from(PAGE_TYPE), fields)
        .await
        .expect("seed page")
}

/// Seed a Comment attached to `post_id` (inline `post` relation).
async fn seed_comment(
    store: &Arc<dyn RhypeStore>,
    post_id: ObjectId,
    status: CommentStatus,
    author_name: &str,
    body: &str,
    created_at: &str,
    parent: Option<ObjectId>,
) -> ObjectId {
    seed_comment_on(
        store,
        "post",
        post_id,
        status,
        author_name,
        body,
        created_at,
        parent,
    )
    .await
}

/// Seed a Comment attached to an entity via the given relation field (`"post"` or
/// `"page"`), with explicit status / author / body / created_at and an optional
/// `parent`.
#[allow(clippy::too_many_arguments)]
async fn seed_comment_on(
    store: &Arc<dyn RhypeStore>,
    relation: &str,
    entity_id: ObjectId,
    status: CommentStatus,
    author_name: &str,
    body: &str,
    created_at: &str,
    parent: Option<ObjectId>,
) -> ObjectId {
    let mut fields: FieldMap = HashMap::new();
    fields.insert(
        "status".to_owned(),
        Value::String(status.as_str().to_owned()),
    );
    fields.insert("body".to_owned(), Value::String(body.to_owned()));
    fields.insert("plaintext".to_owned(), Value::String(body.to_owned()));
    fields.insert(
        "author_name".to_owned(),
        Value::String(author_name.to_owned()),
    );
    fields.insert(
        "created_at".to_owned(),
        Value::DateTime(rfc3339_to_millis(created_at).expect("test seed created_at is RFC3339")),
    );
    fields.insert(relation.to_owned(), Value::U64(entity_id.0));
    if let Some(ObjectId(pid)) = parent {
        fields.insert("parent".to_owned(), Value::U64(pid));
    }
    store
        .create(&TypeName::from(COMMENT_TYPE), fields)
        .await
        .expect("seed comment")
}

/// Approve a comment (moderation action) via the store.
async fn approve(store: &Arc<dyn RhypeStore>, id: ObjectId) {
    let mut patch: FieldMap = HashMap::new();
    patch.insert(
        "status".to_owned(),
        Value::String(CommentStatus::Approved.as_str().to_owned()),
    );
    store
        .update(&TypeName::from(COMMENT_TYPE), id, patch)
        .await
        .expect("approve comment");
}

/// Drive one GET through the real router; return (status, parsed JSON body).
async fn get_json(state: &AppState, path: &str) -> (StatusCode, serde_json::Value) {
    let request = Request::builder()
        .uri(path)
        .body(Body::empty())
        .expect("request builds");
    drive(state, request).await
}

/// Drive one POST with a JSON body through the real router.
async fn post_json(
    state: &AppState,
    path: &str,
    body: serde_json::Value,
) -> (StatusCode, serde_json::Value) {
    let request = Request::builder()
        .method("POST")
        .uri(path)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(body.to_string()))
        .expect("request builds");
    drive(state, request).await
}

/// Drive one POST with a JSON body AND a custom User-Agent header.
async fn post_json_ua(
    state: &AppState,
    path: &str,
    body: serde_json::Value,
    user_agent: &str,
) -> (StatusCode, serde_json::Value) {
    let request = Request::builder()
        .method("POST")
        .uri(path)
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::USER_AGENT, user_agent)
        .body(Body::from(body.to_string()))
        .expect("request builds");
    drive(state, request).await
}

/// Drive one POST with a RAW body and an optional explicit Content-Type, for the
/// extractor-contract tests (malformed JSON, missing Content-Type).
async fn post_raw(
    state: &AppState,
    path: &str,
    content_type: Option<&str>,
    raw_body: &str,
) -> (StatusCode, serde_json::Value) {
    let mut builder = Request::builder().method("POST").uri(path);
    if let Some(ct) = content_type {
        builder = builder.header(header::CONTENT_TYPE, ct);
    }
    let request = builder
        .body(Body::from(raw_body.to_owned()))
        .expect("request builds");
    drive(state, request).await
}

async fn drive(state: &AppState, request: Request<Body>) -> (StatusCode, serde_json::Value) {
    let response = router(state.clone())
        .oneshot(request)
        .await
        .expect("router is infallible");
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("body collects");
    let json: serde_json::Value = if bytes.is_empty() {
        serde_json::Value::Null
    } else {
        serde_json::from_slice(&bytes).expect("response is JSON")
    };
    (status, json)
}

// ---------------------------------------------------------------------------
// Comments — listing + moderation gate
// ---------------------------------------------------------------------------

#[tokio::test]
async fn list_returns_only_approved_comments_chronologically() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, state) = boot_state(tmp.path());
    let post = seed_post(&store, "hello", Status::Published).await;

    // Two approved (out of timestamp order) + one pending + one spam.
    seed_comment(
        &store,
        post,
        CommentStatus::Approved,
        "Bob",
        "second",
        "2026-01-02T00:00:00Z",
        None,
    )
    .await;
    seed_comment(
        &store,
        post,
        CommentStatus::Approved,
        "Alice",
        "first",
        "2026-01-01T00:00:00Z",
        None,
    )
    .await;
    seed_comment(
        &store,
        post,
        CommentStatus::Pending,
        "Mallory",
        "pending",
        "2026-01-03T00:00:00Z",
        None,
    )
    .await;
    seed_comment(
        &store,
        post,
        CommentStatus::Spam,
        "Spammer",
        "spam",
        "2026-01-04T00:00:00Z",
        None,
    )
    .await;

    let (status, body) = get_json(&state, "/api/comments?slug=hello").await;
    assert_eq!(status, StatusCode::OK);
    let arr = body.as_array().expect("array");
    // Only the two approved comments, oldest first.
    assert_eq!(arr.len(), 2, "only approved comments are listed: {body}");
    assert_eq!(arr[0]["body"], "first");
    assert_eq!(arr[0]["author_name"], "Alice");
    assert_eq!(arr[1]["body"], "second");
    // PII is never exposed.
    assert!(arr[0].get("author_email").is_none());
    // No parent => `parent_id` is omitted entirely.
    assert!(arr[0].get("parent_id").is_none());
}

#[tokio::test]
async fn list_exposes_parent_id_for_threaded_replies() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, state) = boot_state(tmp.path());
    let post = seed_post(&store, "hello", Status::Published).await;

    let parent = seed_comment(
        &store,
        post,
        CommentStatus::Approved,
        "Top",
        "top-level",
        "2026-01-01T00:00:00Z",
        None,
    )
    .await;
    seed_comment(
        &store,
        post,
        CommentStatus::Approved,
        "Reply",
        "a reply",
        "2026-01-02T00:00:00Z",
        Some(parent),
    )
    .await;

    let (status, body) = get_json(&state, "/api/comments?slug=hello").await;
    assert_eq!(status, StatusCode::OK);
    let arr = body.as_array().expect("array");
    assert_eq!(arr.len(), 2);
    // The reply (second, chronologically) carries the parent's id.
    let reply = arr.iter().find(|c| c["body"] == "a reply").expect("reply");
    assert_eq!(
        reply["parent_id"].as_u64(),
        Some(parent.0),
        "reply must expose its parent id: {body}"
    );
    let top = arr.iter().find(|c| c["body"] == "top-level").expect("top");
    assert!(top.get("parent_id").is_none(), "top-level has no parent");
}

#[tokio::test]
async fn list_empty_when_no_approved_comments() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, state) = boot_state(tmp.path());
    let post = seed_post(&store, "hello", Status::Published).await;
    seed_comment(
        &store,
        post,
        CommentStatus::Pending,
        "P",
        "pending",
        "2026-01-01T00:00:00Z",
        None,
    )
    .await;

    let (status, body) = get_json(&state, "/api/comments?slug=hello").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body.as_array().expect("array").len(), 0);
}

#[tokio::test]
async fn list_unknown_or_unpublished_slug_is_404() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, state) = boot_state(tmp.path());
    seed_post(&store, "draft", Status::Draft).await;

    let (status, _) = get_json(&state, "/api/comments?slug=nope").await;
    assert_eq!(status, StatusCode::NOT_FOUND, "unknown slug => 404");

    let (status, _) = get_json(&state, "/api/comments?slug=draft").await;
    assert_eq!(status, StatusCode::NOT_FOUND, "draft slug => 404");
}

#[tokio::test]
async fn list_empty_slug_is_400() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (_store, state) = boot_state(tmp.path());
    let (status, body) = get_json(&state, "/api/comments?slug=").await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(body["error"].is_string(), "JSON error body: {body}");
}

// ---------------------------------------------------------------------------
// Extractor contract — malformed/absent input stays inside the JSON envelope
// ---------------------------------------------------------------------------

#[tokio::test]
async fn absent_query_param_is_uniform_json_400() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (_store, state) = boot_state(tmp.path());

    // No `slug` param at all (vs the empty `slug=` case) still returns JSON.
    let (status, body) = get_json(&state, "/api/comments").await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(body["error"].is_string(), "JSON error envelope: {body}");

    // Same for search's `q`.
    let (status, body) = get_json(&state, "/api/search").await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(body["error"].is_string(), "JSON error envelope: {body}");
}

#[tokio::test]
async fn malformed_or_missing_content_type_post_is_uniform_json_400() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, state) = boot_state(tmp.path());
    seed_post(&store, "hello", Status::Published).await;

    // Syntactically malformed JSON body.
    let (status, body) = post_raw(
        &state,
        "/api/comments",
        Some("application/json"),
        "{ not valid json",
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "malformed JSON => 400");
    assert!(body["error"].is_string(), "JSON error envelope: {body}");

    // Valid JSON but no Content-Type header (the Json extractor would reject 415).
    let (status, body) = post_raw(
        &state,
        "/api/comments",
        None,
        &serde_json::json!({ "slug": "hello", "author_name": "A", "body": "hi" }).to_string(),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::BAD_REQUEST,
        "missing content-type => 400"
    );
    assert!(body["error"].is_string(), "JSON error envelope: {body}");

    // Valid JSON, correct Content-Type, but missing the required `author_name` key.
    let (status, body) = post_raw(
        &state,
        "/api/comments",
        Some("application/json"),
        &serde_json::json!({ "slug": "hello", "body": "hi" }).to_string(),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::BAD_REQUEST,
        "missing required key => 400"
    );
    assert!(body["error"].is_string(), "JSON error envelope: {body}");
}

// ---------------------------------------------------------------------------
// Split-out test modules: comment creation, and search handler logic via a
// store double (no ONNX).
// ---------------------------------------------------------------------------

mod closed_comments;
mod comment_create;
mod front_page;
mod search_double;
mod site_closed_comments;
