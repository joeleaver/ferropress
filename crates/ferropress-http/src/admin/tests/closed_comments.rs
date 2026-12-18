//! Closing comments on one post or page from the admin: the detail says whether they are
//! open (an entry that never stored it is), a save sets it or leaves it as it is when the
//! body leaves it out, create takes it, and moderation works on a closed entry. Closing them
//! on the whole site from Settings closes every entry while moderation goes on.

use ferropress_core::{COMMENT_TYPE, CommentStatus};

use super::*;

/// The stored `comments_open` field of entry `id` of type `ty`.
async fn stored(store: &Arc<dyn RhypeStore>, ty: &str, id: u64) -> Option<Value> {
    store
        .get(&TypeName::from(ty), ObjectId(id))
        .await
        .expect("get entry")
        .get("comments_open")
        .cloned()
}

/// A pending visitor comment on `post`, written straight to the store.
async fn pending_comment(store: &Arc<dyn RhypeStore>, post: u64) -> ObjectId {
    let mut f: FieldMap = HashMap::new();
    f.insert(
        "status".to_owned(),
        Value::String(CommentStatus::Pending.as_str().to_owned()),
    );
    f.insert(
        "author_name".to_owned(),
        Value::String("Visitor".to_owned()),
    );
    f.insert("body".to_owned(), Value::String("Late, but…".to_owned()));
    f.insert("created_at".to_owned(), Value::DateTime(60_000));
    f.insert("post".to_owned(), Value::U64(post));
    store
        .create(&TypeName::from(COMMENT_TYPE), f)
        .await
        .expect("seed comment")
}

#[tokio::test]
async fn a_post_save_closes_keeps_and_reopens_comments() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    let cookie = admin_cookie(&state, &store).await;
    let id = seed_post(&store, "hello", Status::Published).await.0;
    let uri = format!("/admin/api/posts/{id}");

    let (code, detail) = req(&state, "GET", &uri, &cookie, None).await;
    assert_eq!(code, StatusCode::OK);
    assert_eq!(detail["comments_open"], true, "an existing post is open");

    let close = post_save_body("hello", serde_json::json!({ "comments_open": false }));
    let (code, body) = req(&state, "PUT", &uri, &cookie, Some(close)).await;
    assert_eq!(code, StatusCode::OK, "{body}");
    assert_eq!(
        stored(&store, POST_TYPE, id).await,
        Some(Value::Bool(false))
    );

    // A save that leaves the field out (an older client) keeps it closed.
    let plain = post_save_body("hello", serde_json::json!({}));
    let (code, body) = req(&state, "PUT", &uri, &cookie, Some(plain)).await;
    assert_eq!(code, StatusCode::OK, "{body}");
    let (_, detail) = req(&state, "GET", &uri, &cookie, None).await;
    assert_eq!(detail["comments_open"], false);

    let reopen = post_save_body("hello", serde_json::json!({ "comments_open": true }));
    let (code, body) = req(&state, "PUT", &uri, &cookie, Some(reopen)).await;
    assert_eq!(code, StatusCode::OK, "{body}");
    let (_, detail) = req(&state, "GET", &uri, &cookie, None).await;
    assert_eq!(detail["comments_open"], true);
}

#[tokio::test]
async fn create_takes_the_setting_for_posts_and_pages() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    let cookie = admin_cookie(&state, &store).await;

    let (code, post) = do_create(
        &state,
        &cookie,
        serde_json::json!({
            "title": "Closed from the start",
            "block_tree": one_paragraph("body"),
            "comments_open": false,
        }),
    )
    .await;
    assert_eq!(code, StatusCode::OK, "{post}");
    let post_id = post["id"].as_u64().expect("id");
    assert_eq!(
        stored(&store, POST_TYPE, post_id).await,
        Some(Value::Bool(false))
    );

    let (code, page) = req(
        &state,
        "POST",
        "/admin/api/pages",
        &cookie,
        Some(serde_json::json!({
            "title": "Colophon",
            "slug": "colophon",
            "status": "published",
            "block_tree": one_paragraph("body"),
            "comments_open": false,
        })),
    )
    .await;
    assert_eq!(code, StatusCode::OK, "{page}");
    let page_id = page["id"].as_u64().expect("id");
    let page_uri = format!("/admin/api/pages/{page_id}");
    let (_, detail) = req(&state, "GET", &page_uri, &cookie, None).await;
    assert_eq!(detail["comments_open"], false);

    // A page save reopens them.
    let (code, body) = req(
        &state,
        "PUT",
        &page_uri,
        &cookie,
        Some(serde_json::json!({
            "title": "Colophon",
            "slug": "colophon",
            "status": "published",
            "block_tree": one_paragraph("body"),
            "parent": null,
            "comments_open": true,
        })),
    )
    .await;
    assert_eq!(code, StatusCode::OK, "{body}");
    let (_, detail) = req(&state, "GET", &page_uri, &cookie, None).await;
    assert_eq!(detail["comments_open"], true);

    // A page created without it is open.
    let other = create_page(&state, &cookie, "about", None, "published").await;
    let (_, detail) = req(
        &state,
        "GET",
        &format!("/admin/api/pages/{other}"),
        &cookie,
        None,
    )
    .await;
    assert_eq!(detail["comments_open"], true);
}

/// Closing comments stops visitors, not moderators: a comment that was waiting when the
/// post closed can still be approved, and the public listing then shows it.
#[tokio::test]
async fn moderation_still_works_on_a_closed_post() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    let cookie = admin_cookie(&state, &store).await;
    let id = seed_post(&store, "hello", Status::Published).await.0;
    let waiting = pending_comment(&store, id).await;
    let close = post_save_body(
        "hello",
        serde_json::json!({ "status": "published", "comments_open": false }),
    );
    let (code, body) = req(
        &state,
        "PUT",
        &format!("/admin/api/posts/{id}"),
        &cookie,
        Some(close),
    )
    .await;
    assert_eq!(code, StatusCode::OK, "{body}");

    let (code, body) = do_json(
        &state,
        "POST",
        &format!("/admin/api/comments/{}/approve", waiting.0),
        &cookie,
        None,
    )
    .await;
    assert_eq!(code, StatusCode::OK, "approve on a closed post: {body}");

    let public = Request::builder()
        .uri("/api/comments?slug=hello")
        .body(Body::empty())
        .unwrap();
    let resp = router(state.clone()).oneshot(public).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let listed = to_json(resp).await;
    assert_eq!(listed.as_array().expect("array").len(), 1, "{listed}");
}

/// Settings › Discussion offers the site-wide switch, on by default. Turned off, a visitor's
/// comment on an open post is refused, the pending one is still approved by a moderator and
/// listed; turned back on, the post takes comments again.
#[tokio::test]
async fn the_site_setting_closes_comments_and_moderation_goes_on() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    let cookie = admin_cookie(&state, &store).await;
    let id = seed_post(&store, "hello", Status::Published).await.0;
    let waiting = pending_comment(&store, id).await;

    let (code, form) = do_json(&state, "GET", "/admin/api/settings", &cookie, None).await;
    assert_eq!(code, StatusCode::OK, "{form}");
    assert_eq!(
        form["values"]["discussion.comments_open"], true,
        "open by default"
    );

    let site = |open: bool| serde_json::json!({ "values": { "discussion.comments_open": open } });
    let (code, body) = do_json(
        &state,
        "PUT",
        "/admin/api/settings",
        &cookie,
        Some(site(false)),
    )
    .await;
    assert_eq!(code, StatusCode::OK, "{body}");

    let visitor = serde_json::json!({ "slug": "hello", "author_name": "Visitor", "body": "Hi" });
    let comment = |body: serde_json::Value| {
        Request::builder()
            .method("POST")
            .uri("/api/comments")
            .header("content-type", "application/json")
            .body(Body::from(body.to_string()))
            .unwrap()
    };
    let resp = router(state.clone())
        .oneshot(comment(visitor.clone()))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::FORBIDDEN, "the site is closed");

    let (code, body) = do_json(
        &state,
        "POST",
        &format!("/admin/api/comments/{}/approve", waiting.0),
        &cookie,
        None,
    )
    .await;
    assert_eq!(code, StatusCode::OK, "approve on a closed site: {body}");
    let public = Request::builder()
        .uri("/api/comments?slug=hello")
        .body(Body::empty())
        .unwrap();
    let resp = router(state.clone()).oneshot(public).await.unwrap();
    assert_eq!(resp.headers()["fp-comments-open"], "false");
    let listed = to_json(resp).await;
    assert_eq!(listed.as_array().expect("array").len(), 1, "{listed}");

    let (code, body) = do_json(
        &state,
        "PUT",
        "/admin/api/settings",
        &cookie,
        Some(site(true)),
    )
    .await;
    assert_eq!(code, StatusCode::OK, "{body}");
    let resp = router(state.clone())
        .oneshot(comment(visitor))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::CREATED, "reopened");
}
