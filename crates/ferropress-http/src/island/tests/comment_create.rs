//! Comment creation over the island API (Post and Page targets): validation,
//! moderation, threading, and the privacy of what the listing exposes.

use super::*;

// ---------------------------------------------------------------------------
// Comments — creation
// ---------------------------------------------------------------------------

#[tokio::test]
async fn post_creates_pending_comment_hidden_until_approved() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, state) = boot_state(tmp.path());
    seed_post(&store, "hello", Status::Published).await;

    // POST a valid comment.
    let (status, body) = post_json(
        &state,
        "/api/comments",
        serde_json::json!({
            "slug": "hello",
            "author_name": "Visitor",
            "author_email": "visitor@example.com",
            "body": "Great post!",
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "create => 201: {body}");
    assert_eq!(body["status"], "pending", "new comments await moderation");
    let new_id = body["id"].as_u64().expect("id");

    // It is NOT visible yet (pending).
    let (_, listed) = get_json(&state, "/api/comments?slug=hello").await;
    assert_eq!(
        listed.as_array().expect("array").len(),
        0,
        "pending comment must be hidden"
    );

    // Approve it, then it appears.
    approve(&store, ObjectId(new_id)).await;
    let (_, listed) = get_json(&state, "/api/comments?slug=hello").await;
    let arr = listed.as_array().expect("array");
    assert_eq!(arr.len(), 1);
    assert_eq!(arr[0]["body"], "Great post!");
    assert_eq!(arr[0]["author_name"], "Visitor");
}

#[tokio::test]
async fn post_threaded_reply_links_to_parent() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, state) = boot_state(tmp.path());
    let post = seed_post(&store, "hello", Status::Published).await;
    let parent = seed_comment(
        &store,
        post,
        CommentStatus::Approved,
        "Top",
        "top",
        "2026-01-01T00:00:00Z",
        None,
    )
    .await;

    let (status, body) = post_json(
        &state,
        "/api/comments",
        serde_json::json!({
            "slug": "hello",
            "author_name": "Replier",
            "body": "I agree",
            "parent_id": parent.0,
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "reply create => 201: {body}");
    approve(&store, ObjectId(body["id"].as_u64().expect("id"))).await;

    let (_, listed) = get_json(&state, "/api/comments?slug=hello").await;
    let arr = listed.as_array().expect("array");
    let reply = arr.iter().find(|c| c["body"] == "I agree").expect("reply");
    assert_eq!(reply["parent_id"].as_u64(), Some(parent.0));
}

#[tokio::test]
async fn post_rejects_parent_from_another_entity() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, state) = boot_state(tmp.path());
    let post_a = seed_post(&store, "post-a", Status::Published).await;
    seed_post(&store, "post-b", Status::Published).await;
    // A comment that belongs to post-a.
    let foreign = seed_comment(
        &store,
        post_a,
        CommentStatus::Approved,
        "X",
        "on a",
        "2026-01-01T00:00:00Z",
        None,
    )
    .await;

    // Replying on post-b with post-a's comment as parent must be rejected.
    let (status, body) = post_json(
        &state,
        "/api/comments",
        serde_json::json!({
            "slug": "post-b",
            "author_name": "Y",
            "body": "wrong parent",
            "parent_id": foreign.0,
        }),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::BAD_REQUEST,
        "cross-entity parent: {body}"
    );
}

#[tokio::test]
async fn post_validation_rejects_bad_input() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, state) = boot_state(tmp.path());
    seed_post(&store, "hello", Status::Published).await;

    // Missing body.
    let (status, _) = post_json(
        &state,
        "/api/comments",
        serde_json::json!({ "slug": "hello", "author_name": "A", "body": "   " }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "blank body");

    // Missing author_name.
    let (status, _) = post_json(
        &state,
        "/api/comments",
        serde_json::json!({ "slug": "hello", "author_name": "", "body": "hi" }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "blank author_name");

    // Bad email.
    let (status, _) = post_json(
        &state,
        "/api/comments",
        serde_json::json!({ "slug": "hello", "author_name": "A", "body": "hi", "author_email": "not-an-email" }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "bad email");

    // Unknown slug.
    let (status, _) = post_json(
        &state,
        "/api/comments",
        serde_json::json!({ "slug": "nope", "author_name": "A", "body": "hi" }),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "unknown slug => 404");
}

#[tokio::test]
async fn post_enforces_length_caps_and_url_scheme() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, state) = boot_state(tmp.path());
    seed_post(&store, "hello", Status::Published).await;

    // author_name over the 100-char cap.
    let (status, _) = post_json(
        &state,
        "/api/comments",
        serde_json::json!({ "slug": "hello", "author_name": "a".repeat(101), "body": "hi" }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "over-long author_name");

    // body over the 10_000-char cap.
    let (status, _) = post_json(
        &state,
        "/api/comments",
        serde_json::json!({ "slug": "hello", "author_name": "A", "body": "x".repeat(10_001) }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "over-long body");

    // A `javascript:` author_url is rejected (stored-XSS guard).
    let (status, _) = post_json(
        &state,
        "/api/comments",
        serde_json::json!({ "slug": "hello", "author_name": "A", "body": "hi", "author_url": "javascript:alert(1)" }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "javascript: url");

    // A control character in author_name is rejected.
    let (status, _) = post_json(
        &state,
        "/api/comments",
        serde_json::json!({ "slug": "hello", "author_name": "Bad\r\nName", "body": "hi" }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "control chars in name");

    // A valid https author_url IS accepted and echoed back (after approval).
    let (status, body) = post_json(
        &state,
        "/api/comments",
        serde_json::json!({ "slug": "hello", "author_name": "A", "body": "hi", "author_url": "https://example.com/me" }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "valid https url accepted");
    approve(&store, ObjectId(body["id"].as_u64().expect("id"))).await;
    let (_, listed) = get_json(&state, "/api/comments?slug=hello").await;
    let arr = listed.as_array().expect("array");
    assert_eq!(arr[0]["author_url"], "https://example.com/me");
}

#[tokio::test]
async fn list_never_exposes_pii_even_when_present() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, state) = boot_state(tmp.path());
    seed_post(&store, "hello", Status::Published).await;

    // Round-trip a comment that DOES carry email + user_agent (UA via header), so
    // the PII gate is load-bearing rather than passing because no PII was stored.
    let (status, body) = post_json_ua(
        &state,
        "/api/comments",
        serde_json::json!({
            "slug": "hello",
            "author_name": "Visitor",
            "author_email": "visitor@example.com",
            "author_url": "https://example.com",
            "body": "hi",
        }),
        "Mozilla/5.0 (test-agent)",
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    approve(&store, ObjectId(body["id"].as_u64().expect("id"))).await;

    let (_, listed) = get_json(&state, "/api/comments?slug=hello").await;
    let comment = &listed.as_array().expect("array")[0];
    // The public DTO must omit every moderation-only PII field …
    assert!(comment.get("author_email").is_none(), "no email: {comment}");
    assert!(comment.get("author_ip").is_none(), "no ip: {comment}");
    assert!(
        comment.get("user_agent").is_none(),
        "no user_agent: {comment}"
    );
    // … while the public author_url IS surfaced.
    assert_eq!(comment["author_url"], "https://example.com");
}

#[tokio::test]
async fn list_drops_parent_id_when_parent_is_not_approved() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, state) = boot_state(tmp.path());
    let post = seed_post(&store, "hello", Status::Published).await;

    // A PENDING parent with an APPROVED reply: the reply must render as top-level,
    // not dangling at a parent that is absent from the (approved-only) listing.
    let pending_parent = seed_comment(
        &store,
        post,
        CommentStatus::Pending,
        "Hidden",
        "held parent",
        "2026-01-01T00:00:00Z",
        None,
    )
    .await;
    seed_comment(
        &store,
        post,
        CommentStatus::Approved,
        "Replier",
        "visible reply",
        "2026-01-02T00:00:00Z",
        Some(pending_parent),
    )
    .await;

    let (status, body) = get_json(&state, "/api/comments?slug=hello").await;
    assert_eq!(status, StatusCode::OK);
    let arr = body.as_array().expect("array");
    assert_eq!(arr.len(), 1, "only the approved reply is listed: {body}");
    assert_eq!(arr[0]["body"], "visible reply");
    assert!(
        arr[0].get("parent_id").is_none(),
        "parent_id to a non-approved parent must be dropped: {body}"
    );
}

// ---------------------------------------------------------------------------
// Comments — the Page entity branch (mirrors the Post suite)
// ---------------------------------------------------------------------------

#[tokio::test]
async fn list_and_create_comments_on_a_page() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, state) = boot_state(tmp.path());
    let page = seed_page(&store, "about", Status::Published).await;

    // A pre-seeded approved comment attached to the Page (via the `page` relation).
    seed_comment_on(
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

    // List resolves the Page's @inverse(Comment.page) thread.
    let (status, body) = get_json(&state, "/api/comments?slug=about").await;
    assert_eq!(status, StatusCode::OK);
    let arr = body.as_array().expect("array");
    assert_eq!(arr.len(), 1, "page comment listed: {body}");
    assert_eq!(arr[0]["body"], "on the page");

    // Create attaches to the Page (the `page` relation branch of create()).
    let (status, created) = post_json(
        &state,
        "/api/comments",
        serde_json::json!({ "slug": "about", "author_name": "V", "body": "new page comment" }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "page create => 201: {created}");
    approve(&store, ObjectId(created["id"].as_u64().expect("id"))).await;
    let (_, listed) = get_json(&state, "/api/comments?slug=about").await;
    assert_eq!(
        listed.as_array().expect("array").len(),
        2,
        "both page comments listed after approval"
    );
}

#[tokio::test]
async fn post_rejects_cross_entity_parent_with_page_target() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, state) = boot_state(tmp.path());
    let post = seed_post(&store, "a-post", Status::Published).await;
    seed_page(&store, "a-page", Status::Published).await;
    // A comment that belongs to the POST.
    let post_comment = seed_comment(
        &store,
        post,
        CommentStatus::Approved,
        "X",
        "on the post",
        "2026-01-01T00:00:00Z",
        None,
    )
    .await;

    // Replying ON THE PAGE with the post's comment as parent must be rejected.
    let (status, body) = post_json(
        &state,
        "/api/comments",
        serde_json::json!({
            "slug": "a-page",
            "author_name": "Y",
            "body": "wrong parent",
            "parent_id": post_comment.0,
        }),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::BAD_REQUEST,
        "post comment as a page reply's parent: {body}"
    );
}
