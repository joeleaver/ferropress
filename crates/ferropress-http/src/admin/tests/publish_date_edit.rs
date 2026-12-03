//! The editable publish date through the admin API: a chosen date backdates, a future
//! one schedules, `null` publishes immediately, and every date is read and written as
//! a wall-clock in the site's time zone. Choosing a date needs publish rights.

use super::*;

use ferropress_core::publish::PUBLISHED_AT;
use ferropress_serve::scheduled::ManualScheduler;
use ferropress_serve::{Clock, ManualTime, ScheduledPublisher};

/// 2026-07-01T12:00:00Z.
const T0: i64 = 1_782_907_200_000;
const DAY: i64 = 86_400_000;

/// [`boot`] with a scheduled publisher on a manual clock at [`T0`], in `zone`.
fn boot_scheduling(dir: &Path, zone: &str) -> (Arc<dyn RhypeStore>, AppState, ManualScheduler) {
    let (store, state) = boot(dir);
    let scheduler = ManualScheduler::new();
    let publisher = ScheduledPublisher::new(
        Arc::clone(&store),
        Arc::new(scheduler.clone()),
        Clock::manual(&ManualTime::at(T0)),
    );
    let state = state.with_scheduled_publisher(publisher);
    let mut settings = (*state.settings.current()).clone();
    settings.timezone = zone.to_owned();
    state.settings.set(settings);
    (store, state, scheduler)
}

async fn stored(store: &Arc<dyn RhypeStore>, id: u64) -> (String, Option<i64>) {
    let row = store
        .get(&TypeName::from(POST_TYPE), ObjectId(id))
        .await
        .expect("get post");
    let status = match row.get("status") {
        Some(Value::String(s)) => s.clone(),
        other => panic!("status {other:?}"),
    };
    (status, row.get(PUBLISHED_AT).and_then(Value::as_datetime))
}

#[tokio::test]
async fn a_chosen_date_backdates_and_reads_back_in_the_site_zone() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, state, _) = boot_scheduling(tmp.path(), "America/Denver");
    let cookie = admin_cookie(&state, &store).await;

    let body = post_save_body(
        "old-news",
        serde_json::json!({ "status": "published", "publish_date": "2020-01-02T03:04" }),
    );
    let (code, resp) = do_create(&state, &cookie, body).await;
    assert_eq!(code, StatusCode::OK, "{resp}");
    // 03:04 in Denver in January (MST, UTC-7) is 10:04 UTC.
    let utc = 1_577_959_440_000;
    assert_eq!(resp["status"], "published");
    assert_eq!(resp["published_at"], utc);
    assert_eq!(resp["publish_date"], "2020-01-02T03:04:00");
    assert_eq!(resp["timezone"], "America/Denver");
    let id = resp["id"].as_u64().expect("id");
    assert_eq!(
        stored(&store, id).await,
        ("published".to_owned(), Some(utc))
    );

    let (code, detail) = do_get(&state, &cookie, id).await;
    assert_eq!(code, StatusCode::OK);
    assert_eq!(detail["publish_date"], "2020-01-02T03:04:00");
    assert_eq!(detail["published_at"], utc);

    // A save that leaves `publish_date` out keeps the chosen date.
    let (code, resp) = send(
        &state,
        "PUT",
        &format!("/admin/api/posts/{id}"),
        &cookie,
        Some(post_save_body(
            "old-news",
            serde_json::json!({ "status": "published" }),
        )),
    )
    .await;
    assert_eq!(code, StatusCode::OK, "{resp}");
    assert_eq!(stored(&store, id).await.1, Some(utc));
}

#[tokio::test]
async fn a_future_date_schedules_and_null_publishes_immediately() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, state, scheduler) = boot_scheduling(tmp.path(), "UTC");
    let cookie = admin_cookie(&state, &store).await;

    // "Publish" with tomorrow's date is stored Scheduled and armed for that instant.
    let body = post_save_body(
        "tomorrow",
        serde_json::json!({ "status": "published", "publish_date": "2026-07-02T12:00" }),
    );
    let (code, resp) = do_create(&state, &cookie, body).await;
    assert_eq!(code, StatusCode::OK, "{resp}");
    assert_eq!(resp["status"], "scheduled");
    let id = resp["id"].as_u64().expect("id");
    assert_eq!(
        stored(&store, id).await,
        ("scheduled".to_owned(), Some(T0 + DAY))
    );
    assert_eq!(scheduler.pending(), vec![T0 + DAY]);

    // Re-dated a day later: one timer, at the new time.
    let uri = format!("/admin/api/posts/{id}");
    let later = serde_json::json!({ "status": "scheduled", "publish_date": "2026-07-03T12:00" });
    let (code, resp) = send(
        &state,
        "PUT",
        &uri,
        &cookie,
        Some(post_save_body("tomorrow", later)),
    )
    .await;
    assert_eq!(code, StatusCode::OK, "{resp}");
    assert_eq!(scheduler.pending(), vec![T0 + 2 * DAY]);

    // "Publish immediately", as the editor sends it (the status it shows, the date
    // cleared): live now, dated now, nothing left armed.
    let now = serde_json::json!({ "status": "scheduled", "publish_date": null });
    let (code, resp) = send(
        &state,
        "PUT",
        &uri,
        &cookie,
        Some(post_save_body("tomorrow", now)),
    )
    .await;
    assert_eq!(code, StatusCode::OK, "{resp}");
    assert_eq!(resp["status"], "published");
    assert_eq!(stored(&store, id).await, ("published".to_owned(), Some(T0)));
    assert!(scheduler.pending().is_empty());
}

#[tokio::test]
async fn bad_dates_are_refused_on_the_publish_date_field() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, state, _) = boot_scheduling(tmp.path(), "America/Denver");
    let cookie = admin_cookie(&state, &store).await;

    for (date, status) in [
        (serde_json::json!("next tuesday"), "published"),
        (serde_json::json!("2026-02-30T10:00"), "published"),
        // Spring-forward: 02:30 doesn't happen in Denver that night.
        (serde_json::json!("2026-03-08T02:30"), "published"),
    ] {
        let body = post_save_body(
            "bad",
            serde_json::json!({ "status": status, "publish_date": date }),
        );
        let (code, resp) = do_create(&state, &cookie, body).await;
        assert_eq!(code, StatusCode::BAD_REQUEST, "{date}: {resp}");
        assert_eq!(resp["field"], "publish_date", "{date}: {resp}");
    }

    // Scheduling a new entry with no date at all.
    let body = post_save_body("undated", serde_json::json!({ "status": "scheduled" }));
    let (code, resp) = do_create(&state, &cookie, body).await;
    assert_eq!(code, StatusCode::BAD_REQUEST, "{resp}");
    assert_eq!(resp["field"], "publish_date", "{resp}");
}

#[tokio::test]
async fn without_a_publisher_a_schedule_is_refused_not_stored() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, state) = boot(tmp.path());
    let cookie = admin_cookie(&state, &store).await;
    let body = post_save_body(
        "never",
        serde_json::json!({ "status": "published", "publish_date": "9000-01-01T00:00" }),
    );
    let (code, _) = do_create(&state, &cookie, body).await;
    assert_eq!(code, StatusCode::INTERNAL_SERVER_ERROR);
    let rows = store.scan(&TypeName::from(POST_TYPE)).await.expect("scan");
    assert!(rows.is_empty(), "nothing was stored");
}

#[tokio::test]
async fn only_a_publisher_may_choose_the_date() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, state, _) = boot_scheduling(tmp.path(), "UTC");
    seed_user(&store, "carla", "hunter2hunter2", "contributor").await;
    seed_user(&store, "arthur", "hunter2hunter2", "author").await;
    let contributor = login_cookie(&state, "carla").await;
    let author = login_cookie(&state, "arthur").await;
    let dated = serde_json::json!({ "publish_date": "2020-01-01T00:00" });

    // A Contributor's draft: fine without a date, refused with one.
    let (code, resp) = do_create(&state, &contributor, post_save_body("c1", dated.clone())).await;
    assert_eq!(code, StatusCode::FORBIDDEN, "{resp}");
    let (code, resp) = do_create(
        &state,
        &contributor,
        post_save_body("c2", serde_json::json!({})),
    )
    .await;
    assert_eq!(code, StatusCode::OK, "{resp}");
    let id = resp["id"].as_u64().expect("id");
    let uri = format!("/admin/api/posts/{id}");
    let (code, resp) = send(
        &state,
        "PUT",
        &uri,
        &contributor,
        Some(post_save_body("c2", dated.clone())),
    )
    .await;
    assert_eq!(code, StatusCode::FORBIDDEN, "{resp}");
    assert_eq!(stored(&store, id).await.1, None);

    // An Author dates their own draft.
    let (code, resp) = do_create(&state, &author, post_save_body("a1", dated)).await;
    assert_eq!(code, StatusCode::OK, "{resp}");
    assert_eq!(resp["publish_date"], "2020-01-01T00:00:00");
}

#[tokio::test]
async fn the_session_names_the_site_zone_for_a_new_entry() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, state, _) = boot_scheduling(tmp.path(), "Asia/Tokyo");
    let cookie = admin_cookie(&state, &store).await;
    let (code, me) = do_json(&state, "GET", "/admin/api/me", &cookie, None).await;
    assert_eq!(code, StatusCode::OK);
    assert_eq!(me["timezone"], "Asia/Tokyo");

    // An unknown zone reads as UTC, the zone the server then converts in.
    let mut settings = (*state.settings.current()).clone();
    settings.timezone = "Mars/Olympus".to_owned();
    state.settings.set(settings);
    let (_, me) = do_json(&state, "GET", "/admin/api/me", &cookie, None).await;
    assert_eq!(me["timezone"], "UTC");
}
