//! The trash through the admin API: moving a post or page there, restoring it,
//! deleting it permanently, and what a save may and may not do around it.

use super::*;

use ferropress_serve::scheduled::ManualScheduler;
use ferropress_serve::{Clock, ManualTime, ScheduledPublisher};

/// 2026-07-01T12:00:00Z.
const T0: i64 = 1_782_907_200_000;

async fn create_post(state: &AppState, cookie: &str, slug: &str, status: &str) -> u64 {
    let body = post_save_body(slug, serde_json::json!({ "status": status }));
    let (code, resp) = do_create(state, cookie, body).await;
    assert_eq!(code, StatusCode::OK, "create {slug}: {resp}");
    resp["id"].as_u64().expect("id")
}

async fn stored_status(store: &Arc<dyn RhypeStore>, type_name: &str, id: u64) -> Option<String> {
    let row = store
        .get(&TypeName::from(type_name), ObjectId(id))
        .await
        .ok()?;
    match row.get("status") {
        Some(Value::String(s)) => Some(s.clone()),
        _ => None,
    }
}

fn ids(list: &serde_json::Value) -> Vec<u64> {
    list.as_array()
        .expect("a list")
        .iter()
        .map(|p| p["id"].as_u64().expect("id"))
        .collect()
}

#[tokio::test]
async fn a_post_goes_to_the_trash_comes_back_as_a_draft_and_lists_follow() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    let cookie = admin_cookie(&state, &store).await;
    let a = create_post(&state, &cookie, "alpha", "published").await;
    let b = create_post(&state, &cookie, "beta", "draft").await;

    let (code, resp) = req(
        &state,
        "POST",
        &format!("/admin/api/posts/{a}/trash"),
        &cookie,
        None,
    )
    .await;
    assert_eq!(code, StatusCode::OK, "{resp}");
    assert_eq!(resp["status"], "trashed");
    let trashed_at = resp["trashed_at"].as_i64().expect("trashed_at");

    // Trashing twice is a no-op that keeps the first time.
    let (code, again) = req(
        &state,
        "POST",
        &format!("/admin/api/posts/{a}/trash"),
        &cookie,
        None,
    )
    .await;
    assert_eq!(code, StatusCode::OK);
    assert_eq!(again["trashed_at"], trashed_at);

    let (_, list) = req(&state, "GET", "/admin/api/posts", &cookie, None).await;
    assert_eq!(
        ids(&list),
        vec![b],
        "the main list leaves trashed posts out"
    );
    let (_, trash) = req(&state, "GET", "/admin/api/posts/trash", &cookie, None).await;
    assert_eq!(ids(&trash), vec![a]);
    assert_eq!(trash[0]["trashed_at"], trashed_at);
    assert!(list[0]["trashed_at"].is_null());

    let (code, resp) = req(
        &state,
        "POST",
        &format!("/admin/api/posts/{a}/restore"),
        &cookie,
        None,
    )
    .await;
    assert_eq!(code, StatusCode::OK, "{resp}");
    assert_eq!(resp["status"], "draft");
    assert!(resp["trashed_at"].is_null());
    assert_eq!(
        stored_status(&store, POST_TYPE, a).await.as_deref(),
        Some("draft")
    );
    let (_, trash) = req(&state, "GET", "/admin/api/posts/trash", &cookie, None).await;
    assert!(ids(&trash).is_empty());

    // Restoring something not in the trash is a conflict.
    let (code, _) = req(
        &state,
        "POST",
        &format!("/admin/api/posts/{a}/restore"),
        &cookie,
        None,
    )
    .await;
    assert_eq!(code, StatusCode::CONFLICT);
}

#[tokio::test]
async fn the_trash_lists_most_recently_trashed_first() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    let cookie = admin_cookie(&state, &store).await;
    let a = create_post(&state, &cookie, "one", "draft").await;
    let b = create_post(&state, &cookie, "two", "draft").await;
    req(
        &state,
        "POST",
        &format!("/admin/api/posts/{a}/trash"),
        &cookie,
        None,
    )
    .await;
    tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    req(
        &state,
        "POST",
        &format!("/admin/api/posts/{b}/trash"),
        &cookie,
        None,
    )
    .await;
    let (_, trash) = req(&state, "GET", "/admin/api/posts/trash", &cookie, None).await;
    assert_eq!(ids(&trash), vec![b, a]);
}

#[tokio::test]
async fn delete_permanently_only_works_from_the_trash() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    let cookie = admin_cookie(&state, &store).await;
    let a = create_post(&state, &cookie, "gone", "draft").await;
    let uri = format!("/admin/api/posts/{a}");

    let (code, resp) = req(&state, "DELETE", &uri, &cookie, None).await;
    assert_eq!(code, StatusCode::CONFLICT, "{resp}");
    assert!(resp["error"].as_str().unwrap().contains("trash"));
    assert!(stored_status(&store, POST_TYPE, a).await.is_some());

    req(&state, "POST", &format!("{uri}/trash"), &cookie, None).await;
    let (code, resp) = req(&state, "DELETE", &uri, &cookie, None).await;
    assert_eq!(code, StatusCode::OK, "{resp}");
    assert_eq!(resp["deleted"], true);
    assert!(stored_status(&store, POST_TYPE, a).await.is_none());
    let (code, _) = req(&state, "GET", &uri, &cookie, None).await;
    assert_eq!(code, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_save_cannot_trash_and_a_trashed_post_cannot_be_edited() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    let cookie = admin_cookie(&state, &store).await;
    let a = create_post(&state, &cookie, "keep", "draft").await;
    let uri = format!("/admin/api/posts/{a}");

    let body = post_save_body("keep", serde_json::json!({ "status": "trashed" }));
    let (code, resp) = req(&state, "PUT", &uri, &cookie, Some(body)).await;
    assert_eq!(code, StatusCode::BAD_REQUEST, "{resp}");
    assert_eq!(resp["field"], "status");

    req(&state, "POST", &format!("{uri}/trash"), &cookie, None).await;
    let body = post_save_body("keep", serde_json::json!({ "status": "draft" }));
    let (code, resp) = req(&state, "PUT", &uri, &cookie, Some(body)).await;
    assert_eq!(code, StatusCode::CONFLICT, "{resp}");
    assert!(resp["error"].as_str().unwrap().contains("restore it"));
    assert_eq!(
        stored_status(&store, POST_TYPE, a).await.as_deref(),
        Some("trashed")
    );
}

#[tokio::test]
async fn a_trashed_post_keeps_its_slug_and_the_conflict_says_so() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    let cookie = admin_cookie(&state, &store).await;
    let a = create_post(&state, &cookie, "taken", "draft").await;
    req(
        &state,
        "POST",
        &format!("/admin/api/posts/{a}/trash"),
        &cookie,
        None,
    )
    .await;

    let body = post_save_body("taken", serde_json::json!({}));
    let (code, resp) = do_create(&state, &cookie, body).await;
    assert_eq!(code, StatusCode::CONFLICT, "{resp}");
    assert_eq!(resp["field"], "slug");
    let msg = resp["error"].as_str().unwrap();
    assert!(msg.contains("in the trash"), "{msg}");

    // Once it's gone for good, the slug is free.
    req(
        &state,
        "DELETE",
        &format!("/admin/api/posts/{a}"),
        &cookie,
        None,
    )
    .await;
    let body = post_save_body("taken", serde_json::json!({}));
    let (code, resp) = do_create(&state, &cookie, body).await;
    assert_eq!(code, StatusCode::OK, "{resp}");
}

#[tokio::test]
async fn trashing_needs_publish_rights_for_a_published_post_and_ownership_always() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    let jane = seed_user(&store, "jane", "hunter2hunter2", "contributor").await;
    seed_user(&store, "bob", "hunter2hunter2", "contributor").await;
    let live = seed_post(&store, "live", Status::Published).await;
    set_author(&store, live, jane).await;
    let draft = seed_post(&store, "mine", Status::Draft).await;
    set_author(&store, draft, jane).await;

    let jane_c = login_cookie(&state, "jane").await;
    let bob_c = login_cookie(&state, "bob").await;

    // Someone else's post is invisible: 404, not 403.
    let (code, _) = req(
        &state,
        "POST",
        &format!("/admin/api/posts/{}/trash", draft.0),
        &bob_c,
        None,
    )
    .await;
    assert_eq!(code, StatusCode::NOT_FOUND);
    // A contributor can't take a published post down.
    let (code, _) = req(
        &state,
        "POST",
        &format!("/admin/api/posts/{}/trash", live.0),
        &jane_c,
        None,
    )
    .await;
    assert_eq!(code, StatusCode::FORBIDDEN);
    assert_eq!(
        stored_status(&store, POST_TYPE, live.0).await.as_deref(),
        Some("published")
    );
    // Their own draft is theirs to trash, restore and delete.
    let base = format!("/admin/api/posts/{}", draft.0);
    let (code, _) = req(&state, "POST", &format!("{base}/trash"), &jane_c, None).await;
    assert_eq!(code, StatusCode::OK);
    let (_, trash) = req(&state, "GET", "/admin/api/posts/trash", &bob_c, None).await;
    assert!(ids(&trash).is_empty(), "the trash is scoped like the list");
    let (code, _) = req(&state, "DELETE", &base, &bob_c, None).await;
    assert_eq!(code, StatusCode::NOT_FOUND);
    let (code, _) = req(&state, "DELETE", &base, &jane_c, None).await;
    assert_eq!(code, StatusCode::OK);
}

#[tokio::test]
async fn trashing_a_scheduled_post_disarms_its_timer() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    let scheduler = ManualScheduler::new();
    let publisher = ScheduledPublisher::new(
        Arc::clone(&store),
        Arc::new(scheduler.clone()),
        Clock::manual(&ManualTime::at(T0)),
    );
    let state = state.with_scheduled_publisher(publisher);
    let cookie = admin_cookie(&state, &store).await;
    let body = post_save_body(
        "later",
        serde_json::json!({ "status": "published", "publish_date": "2026-08-01T09:00" }),
    );
    let (code, resp) = do_create(&state, &cookie, body).await;
    assert_eq!(code, StatusCode::OK, "{resp}");
    assert_eq!(resp["status"], "scheduled");
    assert_eq!(scheduler.pending().len(), 1);
    let id = resp["id"].as_u64().unwrap();

    req(
        &state,
        "POST",
        &format!("/admin/api/posts/{id}/trash"),
        &cookie,
        None,
    )
    .await;
    assert!(scheduler.pending().is_empty(), "the timer is gone");
    assert_eq!(scheduler.run_due(T0 + 90 * 86_400_000).await, 0);
    assert_eq!(
        stored_status(&store, POST_TYPE, id).await.as_deref(),
        Some("trashed")
    );
}

#[tokio::test]
async fn pages_trash_restore_and_refuse_to_delete_a_parent() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    let cookie = admin_cookie(&state, &store).await;
    let parent = create_page(&state, &cookie, "about", None, "published").await;
    let child = create_page(&state, &cookie, "team", Some(parent), "published").await;
    let base = format!("/admin/api/pages/{parent}");

    let (code, resp) = req(&state, "POST", &format!("{base}/trash"), &cookie, None).await;
    assert_eq!(code, StatusCode::OK, "{resp}");
    let (_, list) = req(&state, "GET", "/admin/api/pages", &cookie, None).await;
    assert_eq!(ids(&list), vec![child]);
    let (_, trash) = req(&state, "GET", "/admin/api/pages/trash", &cookie, None).await;
    assert_eq!(ids(&trash), vec![parent]);

    let (code, resp) = req(&state, "DELETE", &base, &cookie, None).await;
    assert_eq!(code, StatusCode::CONFLICT, "{resp}");
    assert!(
        resp["error"].as_str().unwrap().contains("1 child page"),
        "{resp}"
    );

    // With the child gone, the parent can go too.
    let cbase = format!("/admin/api/pages/{child}");
    req(&state, "POST", &format!("{cbase}/trash"), &cookie, None).await;
    let (code, _) = req(&state, "DELETE", &cbase, &cookie, None).await;
    assert_eq!(code, StatusCode::OK);
    let (code, resp) = req(&state, "DELETE", &base, &cookie, None).await;
    assert_eq!(code, StatusCode::OK, "{resp}");
    assert!(stored_status(&store, PAGE_TYPE, parent).await.is_none());
}

#[tokio::test]
async fn a_restored_page_comes_back_as_a_draft() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    let cookie = admin_cookie(&state, &store).await;
    let id = create_page(&state, &cookie, "contact", None, "published").await;
    let base = format!("/admin/api/pages/{id}");
    req(&state, "POST", &format!("{base}/trash"), &cookie, None).await;
    let (code, resp) = req(&state, "POST", &format!("{base}/restore"), &cookie, None).await;
    assert_eq!(code, StatusCode::OK, "{resp}");
    assert_eq!(resp["status"], "draft");
    assert_eq!(
        stored_status(&store, PAGE_TYPE, id).await.as_deref(),
        Some("draft")
    );
}

async fn choose_front_page(state: &AppState, cookie: &str, page: u64) {
    let values = serde_json::json!({
        "reading.show_on_front": "page", "reading.page_on_front": page });
    let (code, resp) = req(
        state,
        "PUT",
        "/admin/api/settings",
        cookie,
        Some(serde_json::json!({ "values": values })),
    )
    .await;
    assert_eq!(code, StatusCode::OK, "{resp}");
}

async fn page_json(state: &AppState, cookie: &str, id: u64) -> serde_json::Value {
    let (code, page) = req(
        state,
        "GET",
        &format!("/admin/api/pages/{id}"),
        cookie,
        None,
    )
    .await;
    assert_eq!(code, StatusCode::OK, "{page}");
    page
}

#[tokio::test]
async fn a_page_says_what_trashing_it_would_leave_behind() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    let cookie = admin_cookie(&state, &store).await;
    let home = create_page(&state, &cookie, "home", None, "published").await;
    let about = create_page(&state, &cookie, "about", None, "published").await;
    create_page(&state, &cookie, "team", Some(about), "published").await;
    create_page(&state, &cookie, "jobs", Some(about), "published").await;
    let plans = create_page(&state, &cookie, "plans", Some(about), "draft").await;
    choose_front_page(&state, &cookie, home).await;

    // The editor's view, fetched fresh when Move to trash is clicked.
    let page = page_json(&state, &cookie, home).await;
    assert_eq!(page["is_front_page"], true);
    assert_eq!(page["live_children"], 0);
    let page = page_json(&state, &cookie, about).await;
    assert_eq!(page["is_front_page"], false);
    assert_eq!(page["live_children"], 2, "the draft child isn't live");

    // The list's view, for its rows' Trash buttons.
    let (_, list) = req(&state, "GET", "/admin/api/pages", &cookie, None).await;
    let row = |id: u64| {
        list.as_array()
            .unwrap()
            .iter()
            .find(|p| p["id"] == id)
            .cloned()
            .unwrap()
    };
    assert_eq!(row(home)["is_front_page"], true);
    assert_eq!(row(home)["live_children"], 0);
    assert_eq!(row(about)["is_front_page"], false);
    assert_eq!(row(about)["live_children"], 2);

    // An unpublished homepage choice already shows the latest posts: no warning.
    choose_front_page(&state, &cookie, plans).await;
    assert_eq!(
        page_json(&state, &cookie, plans).await["is_front_page"],
        false
    );
    assert_eq!(
        page_json(&state, &cookie, home).await["is_front_page"],
        false
    );
}
