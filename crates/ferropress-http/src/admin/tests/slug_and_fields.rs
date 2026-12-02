//! Bug #5: a post/page slug is derived from the title when the client sends none
//! (as term slugs already were), and every editor-field validation error names the
//! field that failed (`{"error": …, "field": "<json key>"}`) so the admin can mark
//! THAT field instead of a generic banner.

use axum::http::StatusCode;
use axum::response::IntoResponse;
use ferropress_core::status::Status;

use super::super::AdminError;
use super::{
    boot, create_page, do_json, do_login, one_paragraph, seed_post, seed_taxonomy, seed_user,
    session_pair, to_json,
};
use crate::AppState;

async fn admin_cookie(state: &AppState, store: &super::Arc<dyn super::RhypeStore>) -> String {
    seed_user(store, "jane", "hunter2hunter2", "administrator").await;
    let (_, cookie, _) = do_login(state, "jane", "hunter2hunter2").await;
    session_pair(&cookie.expect("login sets a cookie"))
}

/// The stored slug of a post, read back through the admin API.
async fn post_slug(state: &AppState, cookie: &str, id: u64) -> String {
    let (code, body) = do_json(
        state,
        "GET",
        &format!("/admin/api/posts/{id}"),
        cookie,
        None,
    )
    .await;
    assert_eq!(code, StatusCode::OK, "{body}");
    body["slug"].as_str().expect("slug").to_owned()
}

/// Assert a response is `code` and attributed to exactly `field`.
#[track_caller]
fn assert_field(got: (StatusCode, serde_json::Value), code: StatusCode, field: &str) {
    let (status, body) = got;
    assert_eq!(status, code, "status for the {field:?} case: {body}");
    assert_eq!(
        body["field"].as_str(),
        Some(field),
        "the error must name the field that failed: {body}"
    );
    assert!(
        body["error"].as_str().is_some_and(|m| !m.is_empty()),
        "the message is still there: {body}"
    );
}

// ---- slug derivation -----------------------------------------------------------

#[tokio::test]
async fn post_create_without_a_slug_derives_it_from_the_title() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    let cookie = admin_cookie(&state, &store).await;

    // Absent `slug` entirely (an API client that only knows the title)…
    let (code, body) = do_json(
        &state,
        "POST",
        "/admin/api/posts",
        &cookie,
        Some(serde_json::json!({
            "title": "Hello, Slug World!",
            "status": "published",
            "block_tree": one_paragraph("x"),
        })),
    )
    .await;
    assert_eq!(code, StatusCode::OK, "{body}");
    let id = body["id"].as_u64().unwrap();
    assert_eq!(
        body["slug"], "hello-slug-world",
        "the response echoes the stored slug"
    );
    assert_eq!(post_slug(&state, &cookie, id).await, "hello-slug-world");

    // …and an empty/blank one (the editor's untouched field) behave the same.
    let (code, body) = do_json(
        &state,
        "POST",
        "/admin/api/posts",
        &cookie,
        Some(serde_json::json!({
            "title": "Second Post",
            "slug": "   ",
            "block_tree": one_paragraph("x"),
        })),
    )
    .await;
    assert_eq!(code, StatusCode::OK, "{body}");
    let id = body["id"].as_u64().unwrap();
    assert_eq!(post_slug(&state, &cookie, id).await, "second-post");
}

#[tokio::test]
async fn post_explicit_slug_wins_over_the_title() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    let cookie = admin_cookie(&state, &store).await;

    let (code, body) = do_json(
        &state,
        "POST",
        "/admin/api/posts",
        &cookie,
        Some(serde_json::json!({
            "title": "A Long Title",
            "slug": "short",
            "block_tree": one_paragraph("x"),
        })),
    )
    .await;
    assert_eq!(code, StatusCode::OK, "{body}");
    let id = body["id"].as_u64().unwrap();
    assert_eq!(post_slug(&state, &cookie, id).await, "short");
}

#[tokio::test]
async fn post_save_with_an_emptied_slug_rederives_it_from_the_title() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    let cookie = admin_cookie(&state, &store).await;
    let id = seed_post(&store, "old-slug", Status::Draft).await.0;

    let (code, body) = do_json(
        &state,
        "PUT",
        &format!("/admin/api/posts/{id}"),
        &cookie,
        Some(serde_json::json!({
            "title": "Renamed Post",
            "slug": "",
            "status": "draft",
            "block_tree": one_paragraph("x"),
        })),
    )
    .await;
    assert_eq!(code, StatusCode::OK, "{body}");
    assert_eq!(body["slug"], "renamed-post");
    assert_eq!(post_slug(&state, &cookie, id).await, "renamed-post");
}

#[tokio::test]
async fn no_slug_and_an_unsluggable_title_is_a_slug_error() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    let cookie = admin_cookie(&state, &store).await;

    for title in ["", "   ", "!!!", "日本語"] {
        let got = do_json(
            &state,
            "POST",
            "/admin/api/posts",
            &cookie,
            Some(serde_json::json!({"title": title, "slug": "", "block_tree": one_paragraph("x")})),
        )
        .await;
        assert_field(got, StatusCode::BAD_REQUEST, "slug");
    }
}

#[tokio::test]
async fn a_derived_slug_that_is_taken_is_a_slug_conflict() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    let cookie = admin_cookie(&state, &store).await;
    seed_post(&store, "hello-world", Status::Published).await;

    let got = do_json(
        &state,
        "POST",
        "/admin/api/posts",
        &cookie,
        Some(serde_json::json!({"title": "Hello World", "block_tree": one_paragraph("x")})),
    )
    .await;
    assert_field(got, StatusCode::CONFLICT, "slug");
}

#[tokio::test]
async fn page_create_without_a_slug_derives_it_from_the_title() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    let cookie = admin_cookie(&state, &store).await;

    let (code, body) = do_json(
        &state,
        "POST",
        "/admin/api/pages",
        &cookie,
        Some(serde_json::json!({"title": "About Us", "block_tree": one_paragraph("x")})),
    )
    .await;
    assert_eq!(code, StatusCode::OK, "{body}");
    assert_eq!(body["path"], "about-us");
    assert_eq!(body["slug"], "about-us");
}

// ---- error → field attribution: posts ----------------------------------------------

#[tokio::test]
async fn post_create_errors_name_the_failing_field() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    let cookie = admin_cookie(&state, &store).await;
    seed_post(&store, "taken", Status::Published).await;
    seed_taxonomy(&store, "category", true, true).await;
    let tree = one_paragraph("x");
    let create =
        |body: serde_json::Value| do_json(&state, "POST", "/admin/api/posts", &cookie, Some(body));

    // slug: malformed, reserved, taken.
    assert_field(
        create(serde_json::json!({"title": "t", "slug": "a/b", "block_tree": tree})).await,
        StatusCode::BAD_REQUEST,
        "slug",
    );
    assert_field(
        create(serde_json::json!({"title": "t", "slug": "feed", "block_tree": tree})).await,
        StatusCode::BAD_REQUEST,
        "slug",
    );
    assert_field(
        create(serde_json::json!({"title": "t", "slug": "taken", "block_tree": tree})).await,
        StatusCode::CONFLICT,
        "slug",
    );
    // status: unknown, and not a legal birth state.
    assert_field(
        create(serde_json::json!({"title": "t", "slug": "ok", "status": "nonsense", "block_tree": tree})).await,
        StatusCode::BAD_REQUEST,
        "status",
    );
    assert_field(
        create(serde_json::json!({"title": "t", "slug": "ok", "status": "trashed", "block_tree": tree})).await,
        StatusCode::BAD_REQUEST,
        "status",
    );
    // block_tree: malformed.
    assert_field(
        create(serde_json::json!({"title": "t", "slug": "ok", "block_tree": {"nope": 1}})).await,
        StatusCode::BAD_REQUEST,
        "block_tree",
    );
    // featured_media: no such media.
    assert_field(
        create(serde_json::json!({"title": "t", "slug": "ok", "block_tree": tree, "featured_media": 999_999})).await,
        StatusCode::BAD_REQUEST,
        "featured_media",
    );
    // terms: no such term.
    assert_field(
        create(
            serde_json::json!({"title": "t", "slug": "ok", "block_tree": tree, "terms": [999_999]}),
        )
        .await,
        StatusCode::BAD_REQUEST,
        "terms",
    );
    // new_terms: unknown taxonomy, and a hierarchical one (inline create is tags-only).
    assert_field(
        create(
            serde_json::json!({"title": "t", "slug": "ok", "block_tree": tree,
            "new_terms": [{"taxonomy": "nope", "name": "X"}]}),
        )
        .await,
        StatusCode::BAD_REQUEST,
        "new_terms",
    );
    assert_field(
        create(
            serde_json::json!({"title": "t", "slug": "ok", "block_tree": tree,
            "new_terms": [{"taxonomy": "category", "name": "X"}]}),
        )
        .await,
        StatusCode::BAD_REQUEST,
        "new_terms",
    );
}

#[tokio::test]
async fn post_save_errors_name_the_failing_field() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    let cookie = admin_cookie(&state, &store).await;
    seed_post(&store, "other", Status::Published).await;
    let id = seed_post(&store, "mine", Status::Published).await.0;
    let tree = one_paragraph("x");
    let uri = format!("/admin/api/posts/{id}");
    let save = |body: serde_json::Value| do_json(&state, "PUT", &uri, &cookie, Some(body));

    assert_field(
        save(serde_json::json!({"title": "t", "slug": "other", "status": "published", "block_tree": tree})).await,
        StatusCode::CONFLICT,
        "slug",
    );
    assert_field(
        save(serde_json::json!({"title": "t", "slug": "mine", "status": "nonsense", "block_tree": tree})).await,
        StatusCode::BAD_REQUEST,
        "status",
    );
    // An illegal transition (published → scheduled) is the status's fault too.
    assert_field(
        save(serde_json::json!({"title": "t", "slug": "mine", "status": "scheduled", "block_tree": tree})).await,
        StatusCode::BAD_REQUEST,
        "status",
    );
    assert_field(
        save(serde_json::json!({"title": "t", "slug": "mine", "status": "published", "block_tree": [1]})).await,
        StatusCode::BAD_REQUEST,
        "block_tree",
    );
}

// ---- error → field attribution: pages ----------------------------------------------

#[tokio::test]
async fn page_errors_name_the_failing_field() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    let cookie = admin_cookie(&state, &store).await;
    let tree = one_paragraph("x");
    let create =
        |body: serde_json::Value| do_json(&state, "POST", "/admin/api/pages", &cookie, Some(body));

    assert_field(
        create(serde_json::json!({"title": "t", "slug": "ok", "block_tree": tree, "template": "no-such-template"})).await,
        StatusCode::BAD_REQUEST,
        "template",
    );
    assert_field(
        create(
            serde_json::json!({"title": "t", "slug": "ok", "block_tree": tree, "parent": 999_999}),
        )
        .await,
        StatusCode::BAD_REQUEST,
        "parent",
    );

    // A path collision is the SLUG's fault when the slug changed…
    let a = create_page(&state, &cookie, "a", None, "draft").await;
    let b = create_page(&state, &cookie, "b", None, "draft").await;
    let _a_child = create_page(&state, &cookie, "x", Some(a), "draft").await;
    let x = create_page(&state, &cookie, "x", Some(b), "draft").await;
    let uri = format!("/admin/api/pages/{b}");
    assert_field(
        do_json(&state, "PUT", &uri, &cookie,
            Some(serde_json::json!({"title": "t", "slug": "a", "status": "draft", "block_tree": tree})))
        .await,
        StatusCode::CONFLICT,
        "slug",
    );
    // …and the PARENT's when only the parent moved (b/x → a/x, which exists).
    let uri = format!("/admin/api/pages/{x}");
    assert_field(
        do_json(&state, "PUT", &uri, &cookie,
            Some(serde_json::json!({"title": "t", "slug": "x", "status": "draft", "block_tree": tree, "parent": a})))
        .await,
        StatusCode::CONFLICT,
        "parent",
    );
}

// ---- the wire contract itself ------------------------------------------------------

#[tokio::test]
async fn on_field_attributes_only_input_errors_and_keeps_the_first_field() {
    let body = |e: AdminError| async move {
        let resp = e.into_response();
        (resp.status(), to_json(resp).await)
    };

    let (code, json) = body(AdminError::BadRequest("bad".into()).on_field("slug")).await;
    assert_eq!(code, StatusCode::BAD_REQUEST);
    assert_eq!(json, serde_json::json!({"error": "bad", "field": "slug"}));

    let (code, json) = body(AdminError::Conflict("taken".into()).on_field("slug")).await;
    assert_eq!(code, StatusCode::CONFLICT);
    assert_eq!(json, serde_json::json!({"error": "taken", "field": "slug"}));

    // A wrapped error keeps its original (more precise) field.
    let (_, json) = body(
        AdminError::BadRequest("bad".into())
            .on_field("new_terms")
            .on_field("terms"),
    )
    .await;
    assert_eq!(json["field"], "new_terms");

    // Not an input problem → no field, and the wire body is unchanged.
    let (code, json) = body(AdminError::NotFound.on_field("slug")).await;
    assert_eq!(code, StatusCode::NOT_FOUND);
    assert_eq!(json, serde_json::json!({"error": "not found"}));
    let (code, json) = body(AdminError::Forbidden.on_field("status")).await;
    assert_eq!(code, StatusCode::FORBIDDEN);
    assert!(json.get("field").is_none(), "{json}");
}
