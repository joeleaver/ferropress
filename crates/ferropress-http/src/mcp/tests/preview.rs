//! The preview tools, checked against the admin's own preview of the same draft.

use axum::http::StatusCode;
use serde_json::json;

use crate::admin::tests::login_cookie;

use super::{admin_get, boot, ok, public_get, refused, token_for};

#[tokio::test]
async fn a_draft_previews_exactly_as_in_the_admin_and_stays_unpublished() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot(dir.path());
    let author = token_for(&store, "ann", "author").await;

    let post = ok(
        &state,
        &author,
        "create_post",
        json!({ "title": "Work in progress", "slug": "wip", "markdown": "Not *yet* live." }),
    )
    .await;
    assert_eq!(post["status"], "draft");
    let id = post["id"].as_u64().unwrap();

    let preview = ok(&state, &author, "preview_post", json!({ "id": id })).await;
    assert_eq!(preview["id"], id);
    let html = preview["html"].as_str().unwrap();
    assert!(html.contains("<em>yet</em>"), "{html}");

    // Byte for byte what the admin's Preview shows the same person.
    let cookie = login_cookie(&state, "ann").await;
    let (status, admin_html) = admin_get(&state, &format!("/admin/preview/{id}"), &cookie).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(html, admin_html);

    // Previewing published nothing.
    assert_eq!(public_get(&state, "/wip").await.0, StatusCode::NOT_FOUND);
    let reread = ok(&state, &author, "get_post", json!({ "id": id })).await;
    assert_eq!(reread["status"], "draft");
}

#[tokio::test]
async fn a_draft_page_previews_exactly_as_in_the_admin() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot(dir.path());
    let editor = token_for(&store, "eve", "editor").await;

    let page = ok(
        &state,
        &editor,
        "create_page",
        json!({ "title": "Colophon", "slug": "colophon", "markdown": "Set in **type**." }),
    )
    .await;
    assert_eq!(page["status"], "draft");
    let id = page["id"].as_u64().unwrap();

    let preview = ok(&state, &editor, "preview_page", json!({ "id": id })).await;
    let html = preview["html"].as_str().unwrap();
    assert!(html.contains("<strong>type</strong>"), "{html}");

    let cookie = login_cookie(&state, "eve").await;
    let (status, admin_html) =
        admin_get(&state, &format!("/admin/preview/page/{id}"), &cookie).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(html, admin_html);
    assert_eq!(
        public_get(&state, "/colophon").await.0,
        StatusCode::NOT_FOUND
    );

    // A page id is not a post id.
    assert_eq!(
        refused(&state, &editor, "preview_post", json!({ "id": id })).await,
        "not_found"
    );
}

#[tokio::test]
async fn preview_follows_the_admins_who_may_see_what_rule() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot(dir.path());
    let ann = token_for(&store, "ann", "contributor").await;
    let bob = token_for(&store, "bob", "contributor").await;
    let editor = token_for(&store, "eve", "editor").await;

    let post = ok(
        &state,
        &ann,
        "create_post",
        json!({ "title": "Ann's draft", "markdown": "Private thoughts." }),
    )
    .await;
    let id = post["id"].as_u64().unwrap();

    // Another contributor can't see it: not_found, as for a missing id, so the
    // answer doesn't reveal that the draft exists.
    assert_eq!(
        refused(&state, &bob, "preview_post", json!({ "id": id })).await,
        "not_found"
    );
    assert_eq!(
        refused(&state, &bob, "preview_post", json!({ "id": 999_999 })).await,
        "not_found"
    );
    // An editor may preview anyone's.
    let seen = ok(&state, &editor, "preview_post", json!({ "id": id })).await;
    assert!(seen["html"].as_str().unwrap().contains("Private thoughts."));

    // The same rule for pages: another author's draft page is not_found to a
    // contributor, and visible to an editor.
    let author = token_for(&store, "ada", "author").await;
    let page = ok(
        &state,
        &author,
        "create_page",
        json!({ "title": "Ada's page", "markdown": "Page in progress." }),
    )
    .await;
    let page_id = page["id"].as_u64().unwrap();
    assert_eq!(
        refused(&state, &bob, "preview_page", json!({ "id": page_id })).await,
        "not_found"
    );
    let seen = ok(&state, &editor, "preview_page", json!({ "id": page_id })).await;
    assert!(seen["html"].as_str().unwrap().contains("Page in progress."));
}
