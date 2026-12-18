//! Comments closed on one entry: the endpoint refuses new comments and replies on it
//! whatever the page shows, still lists its approved comments, and says on the listing
//! (the `fp-comments-open` header) whether the island should show its form.

use super::*;
use crate::island::comments::{COMMENTS_CLOSED_MESSAGE, COMMENTS_OPEN_HEADER};

/// Store `comments_open: open` on the entry, as the admin's save does.
pub(super) async fn set_open(store: &Arc<dyn RhypeStore>, ty: &str, id: ObjectId, open: bool) {
    let mut patch: FieldMap = HashMap::new();
    patch.insert("comments_open".to_owned(), Value::Bool(open));
    store
        .update(&TypeName::from(ty), id, patch)
        .await
        .expect("set comments_open");
}

/// GET the listing for `query`: (status, the `fp-comments-open` header, the comments).
pub(super) async fn listing(
    state: &AppState,
    query: &str,
) -> (StatusCode, Option<String>, serde_json::Value) {
    let request = Request::builder()
        .uri(format!("/api/comments?{query}"))
        .body(Body::empty())
        .expect("request builds");
    let response = router(state.clone())
        .oneshot(request)
        .await
        .expect("router is infallible");
    let status = response.status();
    let header = response
        .headers()
        .get(COMMENTS_OPEN_HEADER)
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("body collects");
    (
        status,
        header,
        serde_json::from_slice(&bytes).expect("JSON"),
    )
}

/// How many comments the store holds.
pub(super) async fn comment_count(store: &Arc<dyn RhypeStore>) -> usize {
    store
        .scan(&TypeName::from(COMMENT_TYPE))
        .await
        .expect("scan comments")
        .len()
}

/// A visitor's comment on the entry at `slug` (a post's slug or a page's path).
pub(super) fn comment(slug: &str, parent: Option<ObjectId>) -> serde_json::Value {
    let mut body = serde_json::json!({
        "slug": slug,
        "author_name": "Visitor",
        "author_email": "visitor@example.com",
        "body": "Am I too late?",
    });
    if let Some(p) = parent {
        body["parent_id"] = serde_json::json!(p.0);
    }
    body
}

/// A post whose comments are closed refuses a new comment and a reply with 403 and
/// writes nothing; its approved comment is still listed, with the header saying closed.
#[tokio::test]
async fn a_closed_post_refuses_comments_and_replies_but_still_lists_them() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, state) = boot_state(tmp.path());
    let post = seed_post(&store, "hello", Status::Published).await;
    let approved = seed_comment(
        &store,
        post,
        CommentStatus::Approved,
        "Reader",
        "first!",
        "2026-01-01T00:00:00Z",
        None,
    )
    .await;
    set_open(&store, POST_TYPE, post, false).await;

    for parent in [None, Some(approved)] {
        let (status, body) = post_json(&state, "/api/comments", comment("hello", parent)).await;
        assert_eq!(
            status,
            StatusCode::FORBIDDEN,
            "refused ({parent:?}): {body}"
        );
        assert_eq!(body["error"], COMMENTS_CLOSED_MESSAGE, "{body}");
    }
    assert_eq!(comment_count(&store).await, 1, "nothing was written");

    let (status, open, listed) = listing(&state, "slug=hello").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(open.as_deref(), Some("false"));
    let names: Vec<&str> = listed
        .as_array()
        .expect("a bare array")
        .iter()
        .map(|c| c["author_name"].as_str().expect("name"))
        .collect();
    assert_eq!(names, ["Reader"], "approved comments stay visible");
}

/// Reopening comments lets the same request through; an entry that never stored the
/// field is open, and its listing says so.
#[tokio::test]
async fn reopened_and_untouched_posts_take_comments() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, state) = boot_state(tmp.path());
    let post = seed_post(&store, "hello", Status::Published).await;

    let (_, open, _) = listing(&state, "slug=hello").await;
    assert_eq!(open.as_deref(), Some("true"), "no field stored: open");

    set_open(&store, POST_TYPE, post, false).await;
    let (status, _) = post_json(&state, "/api/comments", comment("hello", None)).await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    set_open(&store, POST_TYPE, post, true).await;
    let (status, body) = post_json(&state, "/api/comments", comment("hello", None)).await;
    assert_eq!(status, StatusCode::CREATED, "reopened: {body}");
    let (_, open, _) = listing(&state, "slug=hello").await;
    assert_eq!(open.as_deref(), Some("true"));
}

/// A page's comments close the same way: a comment and a reply are refused, and the
/// listing says closed.
#[tokio::test]
async fn a_closed_page_refuses_comments_and_replies() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, state) = boot_state(tmp.path());
    let page = seed_page(&store, "about", Status::Published).await;
    let approved = seed_comment_on(
        &store,
        "page",
        page,
        CommentStatus::Approved,
        "Reader",
        "on the page",
        "2026-01-01T00:00:00Z",
        None,
    )
    .await;
    set_open(&store, PAGE_TYPE, page, false).await;

    for parent in [None, Some(approved)] {
        let (status, body) = post_json(&state, "/api/comments", comment("about", parent)).await;
        assert_eq!(
            status,
            StatusCode::FORBIDDEN,
            "refused ({parent:?}): {body}"
        );
    }
    assert_eq!(comment_count(&store).await, 1, "nothing was written");
    let (_, open, listed) = listing(&state, "slug=about").await;
    assert_eq!(open.as_deref(), Some("false"));
    assert_eq!(listed.as_array().expect("array").len(), 1);
}
