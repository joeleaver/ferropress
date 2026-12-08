//! The excerpt and the permalink through the admin API: an excerpt is plain text,
//! trimmed and capped, kept when a save leaves it out and cleared by `""`; every read
//! and write reports the entry's public path.

use super::*;

async fn stored_excerpt(store: &Arc<dyn RhypeStore>, type_name: &str, id: u64) -> String {
    match store
        .get(&TypeName::from(type_name), ObjectId(id))
        .await
        .expect("get")
        .get("excerpt")
    {
        Some(Value::String(s)) => s.clone(),
        _ => String::new(),
    }
}

#[tokio::test]
async fn a_post_excerpt_round_trips_is_kept_and_clears() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    let cookie = admin_cookie(&state, &store).await;

    let body = post_save_body(
        "hello",
        serde_json::json!({ "excerpt": "  A short summary.  " }),
    );
    let (code, resp) = do_create(&state, &cookie, body).await;
    assert_eq!(code, StatusCode::OK, "{resp}");
    assert_eq!(resp["permalink"], "/hello");
    let id = resp["id"].as_u64().unwrap();
    assert_eq!(
        stored_excerpt(&store, POST_TYPE, id).await,
        "A short summary."
    );

    let (_, detail) = do_get(&state, &cookie, id).await;
    assert_eq!(detail["excerpt"], "A short summary.");
    assert_eq!(detail["permalink"], "/hello");

    // Leaving it out keeps it; a new slug moves the permalink.
    let uri = format!("/admin/api/posts/{id}");
    let (code, resp) = req(
        &state,
        "PUT",
        &uri,
        &cookie,
        Some(post_save_body("hi-there", serde_json::json!({}))),
    )
    .await;
    assert_eq!(code, StatusCode::OK, "{resp}");
    assert_eq!(resp["permalink"], "/hi-there");
    assert_eq!(
        stored_excerpt(&store, POST_TYPE, id).await,
        "A short summary."
    );

    // "" clears it.
    let body = post_save_body("hi-there", serde_json::json!({ "excerpt": "" }));
    let (code, _) = req(&state, "PUT", &uri, &cookie, Some(body)).await;
    assert_eq!(code, StatusCode::OK);
    assert_eq!(stored_excerpt(&store, POST_TYPE, id).await, "");
    let (_, detail) = do_get(&state, &cookie, id).await;
    assert_eq!(detail["excerpt"], "");
}

#[tokio::test]
async fn an_overlong_excerpt_is_refused_on_its_field() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    let cookie = admin_cookie(&state, &store).await;

    let long = "é".repeat(1001);
    let body = post_save_body("long", serde_json::json!({ "excerpt": long }));
    let (code, resp) = do_create(&state, &cookie, body).await;
    assert_eq!(code, StatusCode::BAD_REQUEST, "{resp}");
    assert_eq!(resp["field"], "excerpt");
    assert!(resp["error"].as_str().unwrap().contains("1001 characters"));

    // Exactly 1000 characters (not bytes) is fine.
    let body = post_save_body("long", serde_json::json!({ "excerpt": "é".repeat(1000) }));
    let (code, resp) = do_create(&state, &cookie, body).await;
    assert_eq!(code, StatusCode::OK, "{resp}");
    let id = resp["id"].as_u64().unwrap();

    let body = post_save_body("long", serde_json::json!({ "excerpt": "x".repeat(1001) }));
    let (code, resp) = req(
        &state,
        "PUT",
        &format!("/admin/api/posts/{id}"),
        &cookie,
        Some(body),
    )
    .await;
    assert_eq!(code, StatusCode::BAD_REQUEST, "{resp}");
    assert_eq!(resp["field"], "excerpt");
}

#[tokio::test]
async fn a_page_reports_its_nested_permalink_and_keeps_an_excerpt() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    let cookie = admin_cookie(&state, &store).await;
    let parent = create_page(&state, &cookie, "about", None, "draft").await;

    let (code, resp) = req(
        &state,
        "POST",
        "/admin/api/pages",
        &cookie,
        Some(serde_json::json!({
            "title": "Team",
            "slug": "team",
            "status": "draft",
            "block_tree": one_paragraph("body"),
            "parent": parent,
            "excerpt": "Who we are.",
        })),
    )
    .await;
    assert_eq!(code, StatusCode::OK, "{resp}");
    assert_eq!(resp["permalink"], "/about/team");
    let id = resp["id"].as_u64().unwrap();
    assert_eq!(stored_excerpt(&store, PAGE_TYPE, id).await, "Who we are.");

    let (code, detail) = req(
        &state,
        "GET",
        &format!("/admin/api/pages/{id}"),
        &cookie,
        None,
    )
    .await;
    assert_eq!(code, StatusCode::OK);
    assert_eq!(detail["permalink"], "/about/team");
    assert_eq!(detail["excerpt"], "Who we are.");
}
