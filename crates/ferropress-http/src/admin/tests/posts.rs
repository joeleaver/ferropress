//! Posts: list/get/save round-trip, featured media, create, and save/create validation.

use super::*;

#[tokio::test]
async fn list_get_save_roundtrip_updates_body_and_plaintext() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    seed_user(&store, "jane", "hunter2hunter2", "administrator").await;
    let post_id = seed_post(&store, "hello-world", Status::Published).await;

    let (_, cookie, _) = do_login(&state, "jane", "hunter2hunter2").await;
    let cookie = session_pair(&cookie.unwrap());

    // List includes the seeded post.
    let req = Request::builder()
        .uri("/admin/api/posts")
        .header(header::COOKIE, &cookie)
        .body(Body::empty())
        .unwrap();
    let resp = router(state.clone()).oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let posts = to_json(resp).await;
    let arr = posts.as_array().expect("array");
    assert!(
        arr.iter()
            .any(|p| p["id"] == post_id.0 && p["slug"] == "hello-world"),
        "list must contain the seeded post: {posts}"
    );

    // Get the post's body.
    let req = Request::builder()
        .uri(format!("/admin/api/posts/{}", post_id.0))
        .header(header::COOKIE, &cookie)
        .body(Body::empty())
        .unwrap();
    let resp = router(state.clone()).oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let detail = to_json(resp).await;
    assert_eq!(detail["status"], "published");
    assert!(detail["block_tree"]["blocks"].is_array());

    // Save an edited body.
    let new_tree = one_paragraph("a freshly edited body about ferrous metallurgy");
    let req = Request::builder()
        .method("PUT")
        .uri(format!("/admin/api/posts/{}", post_id.0))
        .header(header::COOKIE, &cookie)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(
            serde_json::json!({
                "title": "Hello, edited",
                "slug": "hello-world",
                "status": "published",
                "block_tree": new_tree,
            })
            .to_string(),
        ))
        .unwrap();
    let resp = router(state.clone()).oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK, "save should succeed");
    let saved = to_json(resp).await;
    assert!(saved["updated_at"].as_i64().unwrap() > 0);

    // Re-read directly from the store: body, title, plaintext, updated_at all updated.
    let obj = store
        .get(&TypeName::from(POST_TYPE), post_id)
        .await
        .expect("get");
    assert!(matches!(obj.get("title"), Some(Value::String(s)) if s == "Hello, edited"));
    let stored_tree = match obj.get("block_tree") {
        Some(Value::Json(j)) => j.clone(),
        other => panic!("block_tree must be Json, got {other:?}"),
    };
    assert_eq!(stored_tree, new_tree, "the edited body must be persisted");
    // plaintext is re-derived from the new body (feeds @vectorize search).
    assert!(
        matches!(obj.get("plaintext"), Some(Value::String(s)) if s.contains("ferrous metallurgy")),
        "plaintext must be re-derived on save: {:?}",
        obj.get("plaintext")
    );
    // The response's `updated_at` is exactly the instant the save stamped.
    assert_eq!(
        obj.get("updated_at"),
        Some(&Value::DateTime(saved["updated_at"].as_i64().unwrap()))
    );
}

/// Stamp a post's timestamps: `created_at` always, `updated_at` only when `Some`
/// (`seed_post` writes no `updated_at`, like a row that was never re-saved).
async fn stamp_times(
    store: &Arc<dyn RhypeStore>,
    id: ObjectId,
    created_at: i64,
    updated_at: Option<i64>,
) {
    let mut patch: FieldMap = HashMap::new();
    patch.insert("created_at".to_owned(), Value::DateTime(created_at));
    if let Some(at) = updated_at {
        patch.insert("updated_at".to_owned(), Value::DateTime(at));
    }
    store
        .update(&TypeName::from(POST_TYPE), id, patch)
        .await
        .expect("stamp times");
}

/// The list's `updated_at` is the row's last-edit instant (falling back to its
/// creation instant when it was never edited), exactly, and the list is sorted on it
/// newest first, so "last edited" in the galley is right.
#[tokio::test]
async fn list_reports_exact_last_edit_times_newest_first() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    let cookie = admin_cookie(&state, &store).await;

    // Created first but edited last: sorts on its edit, not its creation.
    let edited = seed_post(&store, "edited", Status::Published).await;
    stamp_times(&store, edited, 1_700_000_000_000, Some(1_800_000_000_000)).await;
    // Never edited: reports (and sorts on) its creation instant.
    let fresh = seed_post(&store, "fresh", Status::Draft).await;
    stamp_times(&store, fresh, 1_750_000_000_000, None).await;
    // Oldest of all.
    let old = seed_post(&store, "old", Status::Published).await;
    stamp_times(&store, old, 1_600_000_000_000, Some(1_650_000_000_000)).await;

    let (st, list) = do_json(&state, "GET", "/admin/api/posts", &cookie, None).await;
    assert_eq!(st, StatusCode::OK, "{list}");
    let rows: Vec<(u64, i64)> = list
        .as_array()
        .expect("array")
        .iter()
        .map(|p| (p["id"].as_u64().unwrap(), p["updated_at"].as_i64().unwrap()))
        .collect();
    assert_eq!(
        rows,
        vec![
            (edited.0, 1_800_000_000_000),
            (fresh.0, 1_750_000_000_000),
            (old.0, 1_650_000_000_000),
        ]
    );

    // The editor's detail read reports the same instant.
    let (_, detail) = do_get(&state, &cookie, fresh.0).await;
    assert_eq!(detail["updated_at"], 1_750_000_000_000_i64);
}

#[tokio::test]
async fn featured_media_set_read_and_cleared() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    seed_user(&store, "jane", "hunter2hunter2", "administrator").await;
    let post_id = seed_post(&store, "featured", Status::Published).await;
    let uuid = "0191aaaa-bbbb-cccc-dddd-eeeeeeeeeeee";
    let media_id = seed_media(&store, uuid).await;

    let (_, cookie, _) = do_login(&state, "jane", "hunter2hunter2").await;
    let cookie = session_pair(&cookie.unwrap());

    let save_body = |featured: serde_json::Value| {
        serde_json::json!({
            "title": "Featured",
            "slug": "featured",
            "status": "published",
            "block_tree": one_paragraph("body"),
            "featured_media": featured,
        })
        .to_string()
    };
    let put = |body: String| {
        Request::builder()
            .method("PUT")
            .uri(format!("/admin/api/posts/{}", post_id.0))
            .header(header::COOKIE, &cookie)
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body))
            .unwrap()
    };
    let get = || {
        Request::builder()
            .uri(format!("/admin/api/posts/{}", post_id.0))
            .header(header::COOKIE, &cookie)
            .body(Body::empty())
            .unwrap()
    };

    // Save WITH a featured image → get_one returns {id, url} keyed by the uuid.
    let resp = router(state.clone())
        .oneshot(put(save_body(serde_json::json!(media_id.0))))
        .await
        .unwrap();
    assert_eq!(
        resp.status(),
        StatusCode::OK,
        "save with featured should succeed"
    );
    let detail = to_json(router(state.clone()).oneshot(get()).await.unwrap()).await;
    assert_eq!(detail["featured_media"]["id"], media_id.0);
    assert_eq!(detail["featured_media"]["url"], format!("/media/{uuid}"));

    // The list row carries the same thumbnail URL.
    let list = to_json(
        router(state.clone())
            .oneshot(
                Request::builder()
                    .uri("/admin/api/posts")
                    .header(header::COOKIE, &cookie)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap(),
    )
    .await;
    assert!(
        list.as_array().unwrap().iter().any(|p| p["id"] == post_id.0
            && p["featured_media"]["url"] == format!("/media/{uuid}")),
        "list row must carry featured_media: {list}"
    );

    // Save with null clears the relation.
    let resp = router(state.clone())
        .oneshot(put(save_body(serde_json::Value::Null)))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let detail = to_json(router(state.clone()).oneshot(get()).await.unwrap()).await;
    assert!(
        detail["featured_media"].is_null(),
        "featured should be cleared: {detail}"
    );

    // A nonexistent featured id is rejected up front (no half-save).
    let resp = router(state.clone())
        .oneshot(put(save_body(serde_json::json!(9_999_999))))
        .await
        .unwrap();
    assert_eq!(
        resp.status(),
        StatusCode::BAD_REQUEST,
        "a bogus featured_media id must 400"
    );
}

#[tokio::test]
async fn create_with_featured_then_replace_keeps_it_to_one() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    seed_user(&store, "jane", "hunter2hunter2", "administrator").await;
    let a = seed_media(&store, "0191aaaa-0000-7000-8000-000000000001").await;
    let b = seed_media(&store, "0191bbbb-0000-7000-8000-000000000002").await;

    let (_, cookie, _) = do_login(&state, "jane", "hunter2hunter2").await;
    let cookie = session_pair(&cookie.unwrap());

    // Create a post WITH a featured image (the create path + its link).
    let (status, body) = do_create(
        &state,
        &cookie,
        serde_json::json!({
            "title": "New", "slug": "new-featured",
            "block_tree": one_paragraph("body"), "featured_media": a.0,
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "create body: {body}");
    let post_id = body["id"].as_u64().expect("new id");

    let get = |cookie: &str| {
        Request::builder()
            .uri(format!("/admin/api/posts/{post_id}"))
            .header(header::COOKIE, cookie)
            .body(Body::empty())
            .unwrap()
    };
    let detail = to_json(router(state.clone()).oneshot(get(&cookie)).await.unwrap()).await;
    assert_eq!(detail["featured_media"]["id"], a.0, "create must attach A");

    // Replace A -> B on save.
    let resp = router(state.clone())
        .oneshot(
            Request::builder()
                .method("PUT")
                .uri(format!("/admin/api/posts/{post_id}"))
                .header(header::COOKIE, &cookie)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    serde_json::json!({
                        "title": "New", "slug": "new-featured", "status": "draft",
                        "block_tree": one_paragraph("body"), "featured_media": b.0,
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let detail = to_json(router(state.clone()).oneshot(get(&cookie)).await.unwrap()).await;
    assert_eq!(
        detail["featured_media"]["id"], b.0,
        "A must be replaced by B"
    );

    // The to-one invariant: exactly ONE featured link remains (no A+B accumulation).
    let links = store
        .get_links(&Edge {
            type_name: TypeName::from(POST_TYPE),
            id: ObjectId(post_id),
            field: "featured_media".to_owned(),
        })
        .await
        .unwrap();
    assert_eq!(links.len(), 1, "exactly one featured link");
    assert_eq!(links[0].0, b, "the single link is B");

    // Create with a nonexistent featured id is rejected (create's up-front guard).
    let (status, _) = do_create(
        &state,
        &cookie,
        serde_json::json!({
            "title": "Bad", "slug": "bad-featured",
            "block_tree": one_paragraph("x"), "featured_media": 9_999_999,
        }),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::BAD_REQUEST,
        "bogus featured id must 400 on create"
    );
}

#[tokio::test]
async fn save_rejects_bad_input() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    seed_user(&store, "jane", "hunter2hunter2", "administrator").await;
    let post_id = seed_post(&store, "hello", Status::Published).await;
    let (_, cookie, _) = do_login(&state, "jane", "hunter2hunter2").await;
    let cookie = session_pair(&cookie.unwrap());

    let put = |body: serde_json::Value| {
        let cookie = cookie.clone();
        let state = state.clone();
        async move {
            let req = Request::builder()
                .method("PUT")
                .uri(format!("/admin/api/posts/{}", post_id.0))
                .header(header::COOKIE, cookie)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(body.to_string()))
                .unwrap();
            router(state).oneshot(req).await.unwrap().status()
        }
    };
    let good_tree = one_paragraph("x");

    // Empty slug with no slug-worthy title to derive one from.
    assert_eq!(
        put(
            serde_json::json!({"title":"!!","slug":"  ","status":"published","block_tree":good_tree})
        )
        .await,
        StatusCode::BAD_REQUEST
    );
    // Unknown status.
    assert_eq!(
        put(serde_json::json!({"title":"t","slug":"hello","status":"nonsense","block_tree":good_tree}))
            .await,
        StatusCode::BAD_REQUEST
    );
    // Malformed block tree.
    assert_eq!(
        put(serde_json::json!({"title":"t","slug":"hello","status":"published","block_tree":{"nope":1}}))
            .await,
        StatusCode::BAD_REQUEST
    );
    // Illegal transition: published -> pending is not allowed.
    assert_eq!(
        put(serde_json::json!({"title":"t","slug":"hello","status":"pending","block_tree":good_tree}))
            .await,
        StatusCode::BAD_REQUEST
    );
}

#[tokio::test]
async fn save_rejects_a_slug_taken_by_another_post() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    seed_user(&store, "jane", "hunter2hunter2", "administrator").await;
    let a = seed_post(&store, "iron-oxide", Status::Published).await;
    let b = seed_post(&store, "hello", Status::Published).await;
    let (_, cookie, _) = do_login(&state, "jane", "hunter2hunter2").await;
    let cookie = session_pair(&cookie.unwrap());
    let tree = one_paragraph("body");

    // Saving post B with A's slug is a 409 conflict (would make one unreachable).
    let req = Request::builder()
        .method("PUT")
        .uri(format!("/admin/api/posts/{}", b.0))
        .header(header::COOKIE, &cookie)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(
            serde_json::json!({"title":"t","slug":"iron-oxide","status":"published","block_tree":tree})
                .to_string(),
        ))
        .unwrap();
    assert_eq!(
        router(state.clone()).oneshot(req).await.unwrap().status(),
        StatusCode::CONFLICT
    );

    // But saving post A with its OWN slug is fine (self is not a clash).
    let req = Request::builder()
        .method("PUT")
        .uri(format!("/admin/api/posts/{}", a.0))
        .header(header::COOKIE, &cookie)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(
            serde_json::json!({"title":"t","slug":"iron-oxide","status":"published","block_tree":tree})
                .to_string(),
        ))
        .unwrap();
    assert_eq!(
        router(state).oneshot(req).await.unwrap().status(),
        StatusCode::OK
    );
}

#[tokio::test]
async fn create_stamps_a_full_post_and_attributes_the_author() {
    use ferropress_core::query::Edge;

    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    let jane = seed_user(&store, "jane", "hunter2hunter2", "administrator").await;
    let (_, cookie, _) = do_login(&state, "jane", "hunter2hunter2").await;
    let cookie = session_pair(&cookie.unwrap());

    // Create a blank draft (no status → defaults to Draft).
    let (status, body) = do_create(
        &state,
        &cookie,
        serde_json::json!({
            "title": "A new dispatch",
            "slug": "a-new-dispatch",
            "block_tree": one_paragraph("first words on the sheet"),
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "create body: {body}");
    let new_id = body["id"].as_u64().expect("create returns an id");
    assert!(body["created_at"].as_i64().unwrap() > 0);

    // The post is readable, is a Draft, and carries the derived + stamped fields.
    let obj = store
        .get(&TypeName::from(POST_TYPE), ObjectId(new_id))
        .await
        .expect("get created");
    assert!(matches!(obj.get("title"), Some(Value::String(s)) if s == "A new dispatch"));
    assert!(matches!(obj.get("slug"), Some(Value::String(s)) if s == "a-new-dispatch"));
    assert!(matches!(obj.get("status"), Some(Value::String(s)) if s == Status::Draft.as_str()));
    assert!(matches!(obj.get("post_type"), Some(Value::String(s)) if s == "post"));
    assert!(
        matches!(obj.get("uuid"), Some(Value::String(s)) if !s.is_empty()),
        "a fresh uuid must be stamped: {:?}",
        obj.get("uuid")
    );
    assert!(
        matches!(obj.get("plaintext"), Some(Value::String(s)) if s.contains("first words")),
        "plaintext must be derived on create: {:?}",
        obj.get("plaintext")
    );
    assert!(matches!(obj.get("created_at"), Some(Value::DateTime(_))));
    assert!(matches!(obj.get("updated_at"), Some(Value::DateTime(_))));

    // The post is attributed to its creator via the `author` relation.
    let links = store
        .get_links(&Edge {
            type_name: TypeName::from(POST_TYPE),
            id: ObjectId(new_id),
            field: "author".to_owned(),
        })
        .await
        .expect("get author links");
    assert!(
        links.iter().any(|(id, _)| *id == jane),
        "the new post must be linked to its author {jane:?}: {links:?}"
    );

    // It shows up in the galley list.
    let req = Request::builder()
        .uri("/admin/api/posts")
        .header(header::COOKIE, &cookie)
        .body(Body::empty())
        .unwrap();
    let listed = to_json(router(state).oneshot(req).await.unwrap()).await;
    assert!(
        listed
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p["id"] == new_id && p["slug"] == "a-new-dispatch"),
        "list must contain the created post: {listed}"
    );
}

#[tokio::test]
async fn create_accepts_an_explicit_publishable_status() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    seed_user(&store, "jane", "hunter2hunter2", "administrator").await;
    let (_, cookie, _) = do_login(&state, "jane", "hunter2hunter2").await;
    let cookie = session_pair(&cookie.unwrap());

    let (status, body) = do_create(
        &state,
        &cookie,
        serde_json::json!({
            "title": "Straight to press",
            "slug": "straight-to-press",
            "status": "published",
            "block_tree": one_paragraph("body"),
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "create body: {body}");
    let obj = store
        .get(
            &TypeName::from(POST_TYPE),
            ObjectId(body["id"].as_u64().unwrap()),
        )
        .await
        .expect("get");
    assert!(matches!(obj.get("status"), Some(Value::String(s)) if s == Status::Published.as_str()));
}

#[tokio::test]
async fn create_rejects_bad_input() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    seed_user(&store, "jane", "hunter2hunter2", "administrator").await;
    seed_post(&store, "taken-slug", Status::Published).await;
    let (_, cookie, _) = do_login(&state, "jane", "hunter2hunter2").await;
    let cookie = session_pair(&cookie.unwrap());
    let good_tree = one_paragraph("x");

    // Empty slug with no slug-worthy title to derive one from.
    assert_eq!(
        do_create(
            &state,
            &cookie,
            serde_json::json!({"title":"!!","slug":"  ","block_tree":good_tree})
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    // A slug another post already holds is a conflict.
    assert_eq!(
        do_create(
            &state,
            &cookie,
            serde_json::json!({"title":"t","slug":"taken-slug","block_tree":good_tree})
        )
        .await
        .0,
        StatusCode::CONFLICT
    );
    // Unknown status.
    assert_eq!(
        do_create(
            &state,
            &cookie,
            serde_json::json!({"title":"t","slug":"ok","status":"nonsense","block_tree":good_tree})
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    // A status that isn't a legal birth state: nothing is born in the trash. (Private
    // is: a publish act, covered in `import_services`.)
    for bad in ["trashed"] {
        assert_eq!(
            do_create(
                &state,
                &cookie,
                serde_json::json!({"title":"t","slug":"ok","status":bad,"block_tree":good_tree})
            )
            .await
            .0,
            StatusCode::BAD_REQUEST,
            "status {bad:?} must be rejected at create"
        );
    }
    // Malformed block tree.
    assert_eq!(
        do_create(
            &state,
            &cookie,
            serde_json::json!({"title":"t","slug":"ok","block_tree":{"nope":1}})
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
}

#[tokio::test]
async fn create_requires_a_session_and_the_capability() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    seed_user(&store, "sam", "passwordpassword", "subscriber").await;
    let tree = one_paragraph("x");

    // No session → 401.
    let req = Request::builder()
        .method("POST")
        .uri("/admin/api/posts")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(
            serde_json::json!({"title":"t","slug":"nope","block_tree":tree}).to_string(),
        ))
        .unwrap();
    assert_eq!(
        router(state.clone()).oneshot(req).await.unwrap().status(),
        StatusCode::UNAUTHORIZED
    );

    // Authenticated but under-privileged → 403.
    let (_, cookie, _) = do_login(&state, "sam", "passwordpassword").await;
    let cookie = session_pair(&cookie.unwrap());
    assert_eq!(
        do_create(
            &state,
            &cookie,
            serde_json::json!({"title":"t","slug":"nope","block_tree":one_paragraph("x")})
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
}
