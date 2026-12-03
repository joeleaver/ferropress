//! Widgets (split write contract, S4): CRUD, the composite GET's area list, capability gate,
//! stale-rev guard, unknown-kind rows, and create/update input hygiene.

use super::*;

/// Seed a `Widget` row DIRECTLY via the store (bypassing the admin API's kind
/// registry check) — the unknown-kind-row shape MF9 requires the composite GET
/// to surface, never filter.
async fn seed_widget_direct(
    store: &Arc<dyn RhypeStore>,
    area: &str,
    widget_order: i32,
    kind: &str,
    title: &str,
    config: serde_json::Value,
) -> ObjectId {
    let mut f: FieldMap = HashMap::new();
    f.insert("area".to_owned(), Value::String(area.to_owned()));
    f.insert("widget_order".to_owned(), Value::I32(widget_order));
    f.insert("kind".to_owned(), Value::String(kind.to_owned()));
    f.insert("title".to_owned(), Value::String(title.to_owned()));
    f.insert("config".to_owned(), Value::Json(config));
    f.insert("meta".to_owned(), Value::Json(serde_json::json!({})));
    store
        .create(&TypeName::from(WIDGET_TYPE), f)
        .await
        .expect("seed widget")
}

#[tokio::test]
async fn widget_crud_roundtrip_and_composite_get_shape() {
    let tmp = tempfile::tempdir().unwrap();
    let (_store, state) = boot(tmp.path());
    seed_user(&_store, "ed", "hunter2hunter2", "editor").await;
    let cookie = login_cookie(&state, "ed").await;

    let (st, created) = create_widget(
        &state,
        &cookie,
        "sidebar",
        "text",
        Some("My Widget"),
        Some(serde_json::json!({ "content": "hello" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{created}");
    assert_eq!(created["area"], "sidebar");
    assert_eq!(created["kind"], "text");
    assert_eq!(created["title"], "My Widget");
    assert_eq!(created["widget_order"], 0);
    assert_eq!(
        created["rev"], 0,
        "no settle-touch: a Widget has no relation to settle"
    );
    assert_eq!(created["config"]["content"], "hello");
    let id = created["id"].as_u64().unwrap();

    let (st, dto) = do_json(&state, "GET", "/admin/api/widgets", &cookie, None).await;
    assert_eq!(st, StatusCode::OK, "{dto}");
    let widgets = dto["widgets"].as_array().unwrap();
    assert_eq!(widgets.len(), 1);
    assert_eq!(widgets[0]["id"].as_u64().unwrap(), id);
    assert_eq!(dto["kinds"].as_array().unwrap().len(), 12, "{dto}");

    let areas = dto["areas"].as_array().unwrap();
    let inactive = areas.iter().find(|a| a["key"] == "_inactive").unwrap();
    assert_eq!(inactive["system"], true);
    assert_eq!(inactive["declared"], false);
    assert_eq!(inactive["label"], "Inactive");
    // The live theme's declared areas lead, in its key order, then the parking
    // column (the built-in theme declares `footer` and `sidebar`).
    let keys: Vec<&str> = areas.iter().map(|a| a["key"].as_str().unwrap()).collect();
    assert_eq!(keys, ["footer", "sidebar", "_inactive"], "{dto}");
    let sidebar_row = areas.iter().find(|a| a["key"] == "sidebar").unwrap();
    assert_eq!(sidebar_row["declared"], true);
    assert_eq!(sidebar_row["system"], false);
    assert_eq!(sidebar_row["label"], "Sidebar");

    let (st, updated) = do_json(
        &state,
        "PUT",
        &format!("/admin/api/widgets/{id}"),
        &cookie,
        Some(
            serde_json::json!({ "expected_rev": 0, "title": "Renamed", "config": { "content": "updated" } }),
        ),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{updated}");
    assert_eq!(updated["title"], "Renamed");
    assert_eq!(updated["config"]["content"], "updated");
    assert_eq!(updated["rev"], 1);
    // title+config PUT never touches area/widget_order.
    assert_eq!(updated["area"], "sidebar");
    assert_eq!(updated["widget_order"], 0);

    let (st, _b) = do_json(
        &state,
        "DELETE",
        &format!("/admin/api/widgets/{id}"),
        &cookie,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::NO_CONTENT);
    let (st, dto) = do_json(&state, "GET", "/admin/api/widgets", &cookie, None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(dto["widgets"].as_array().unwrap().len(), 0);
}

#[tokio::test]
async fn widget_endpoints_require_manage_widgets_capability() {
    let tmp = tempfile::tempdir().unwrap();
    let (_store, state) = boot(tmp.path());
    seed_user(&_store, "sub", "hunter2hunter2", "subscriber").await;
    seed_user(&_store, "ed", "hunter2hunter2", "editor").await;
    let sub_cookie = login_cookie(&state, "sub").await;
    let ed_cookie = login_cookie(&state, "ed").await;

    let (st, _b) = do_json(&state, "GET", "/admin/api/widgets", &sub_cookie, None).await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    let (st, _b) = create_widget(&state, &sub_cookie, "sidebar", "text", None, None).await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    let (st, _b) = do_json(
        &state,
        "PUT",
        "/admin/api/widgets/order",
        &sub_cookie,
        Some(serde_json::json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);

    // The two DESTRUCTIVE per-widget routes — real widget, real body (so the
    // capability check, not a 400/404 on malformed input, is what fires).
    let (_st, created) =
        create_widget(&state, &ed_cookie, "sidebar", "text", Some("Orig"), None).await;
    let id = created["id"].as_u64().unwrap();

    let (st, _b) = do_json(
        &state,
        "PUT",
        &format!("/admin/api/widgets/{id}"),
        &sub_cookie,
        Some(serde_json::json!({ "expected_rev": 0, "title": "Hijacked", "config": {} })),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    let (st, _b) = do_json(
        &state,
        "DELETE",
        &format!("/admin/api/widgets/{id}"),
        &sub_cookie,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);

    // Prove both were true no-ops, not just status-coded: the widget still
    // exists, unrenamed, at its original rev.
    let (_st, dto) = do_json(&state, "GET", "/admin/api/widgets", &ed_cookie, None).await;
    let row = dto["widgets"]
        .as_array()
        .unwrap()
        .iter()
        .find(|w| w["id"].as_u64().unwrap() == id)
        .expect("the widget still exists — DELETE was a no-op");
    assert_eq!(row["title"], "Orig", "PUT was a no-op: {dto}");
    assert_eq!(row["rev"], 0, "PUT was a no-op: {dto}");
}

#[tokio::test]
async fn widget_update_refuses_a_stale_expected_rev_and_writes_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    let (_store, state) = boot(tmp.path());
    seed_user(&_store, "ed", "hunter2hunter2", "editor").await;
    let cookie = login_cookie(&state, "ed").await;

    let (_st, created) =
        create_widget(&state, &cookie, "sidebar", "text", Some("Orig"), None).await;
    let id = created["id"].as_u64().unwrap();
    assert_eq!(created["rev"], 0);

    let (st, updated) = do_json(
        &state,
        "PUT",
        &format!("/admin/api/widgets/{id}"),
        &cookie,
        Some(serde_json::json!({ "expected_rev": 0, "title": "First edit", "config": {} })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{updated}");
    assert_eq!(updated["rev"], 1);

    // The SAME stale rev (0) again — refused, 409, unchanged.
    let (st, conflict) = do_json(
        &state,
        "PUT",
        &format!("/admin/api/widgets/{id}"),
        &cookie,
        Some(serde_json::json!({ "expected_rev": 0, "title": "Stale write", "config": {} })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{conflict}");

    let (_st, dto) = do_json(&state, "GET", "/admin/api/widgets", &cookie, None).await;
    let row = &dto["widgets"].as_array().unwrap()[0];
    assert_eq!(
        row["title"], "First edit",
        "a stale-rev write must NOT have applied: {dto}"
    );
    assert_eq!(
        row["rev"], 1,
        "a refused write must not advance the rev: {dto}"
    );
}

/// PUT/DELETE `/admin/api/widgets/{id}` for an id that never existed → 404 —
/// pins the explicit get-first shape both handlers document. The PUT body is
/// well-formed (`config: {}` against the `text` kind coerces cleanly) so the
/// store `get` is actually reached and asserting 404 (never 409) also pins
/// that the existence check precedes the `expected_rev` check.
#[tokio::test]
async fn missing_widget_id_404s_on_update_and_delete() {
    let tmp = tempfile::tempdir().unwrap();
    let (_store, state) = boot(tmp.path());
    seed_user(&_store, "ed", "hunter2hunter2", "editor").await;
    let cookie = login_cookie(&state, "ed").await;

    let (st, body) = do_json(
        &state,
        "PUT",
        "/admin/api/widgets/999999",
        &cookie,
        Some(serde_json::json!({ "expected_rev": 0, "title": "x", "config": {} })),
    )
    .await;
    assert_eq!(st, StatusCode::NOT_FOUND, "{body}");

    let (st, body) = do_json(&state, "DELETE", "/admin/api/widgets/999999", &cookie, None).await;
    assert_eq!(st, StatusCode::NOT_FOUND, "{body}");
}

#[tokio::test]
async fn the_51st_widget_in_an_area_is_rejected() {
    let tmp = tempfile::tempdir().unwrap();
    let (_store, state) = boot(tmp.path());
    seed_user(&_store, "ed", "hunter2hunter2", "editor").await;
    let cookie = login_cookie(&state, "ed").await;

    for i in 0..50 {
        let (st, body) = create_widget(&state, &cookie, "sidebar", "text", None, None).await;
        assert_eq!(st, StatusCode::OK, "widget {i}: {body}");
    }
    let (st, body) = create_widget(&state, &cookie, "sidebar", "text", None, None).await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{body}");
}

#[tokio::test]
async fn an_unknown_kind_row_is_returned_not_filtered_and_only_deletable() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    seed_user(&store, "ed", "hunter2hunter2", "editor").await;
    let cookie = login_cookie(&state, "ed").await;

    let id = seed_widget_direct(
        &store,
        "sidebar",
        0,
        "some_future_kind",
        "Mystery",
        serde_json::json!({ "whatever": "stays intact" }),
    )
    .await;

    let (st, dto) = do_json(&state, "GET", "/admin/api/widgets", &cookie, None).await;
    assert_eq!(st, StatusCode::OK, "{dto}");
    let row = dto["widgets"]
        .as_array()
        .unwrap()
        .iter()
        .find(|w| w["id"].as_u64().unwrap() == id.0)
        .expect("an unknown-kind row is present, never filtered out");
    assert_eq!(row["kind"], "some_future_kind");
    assert_eq!(row["config"]["whatever"], "stays intact");

    // It cannot be edited...
    let (st, body) = do_json(
        &state,
        "PUT",
        &format!("/admin/api/widgets/{}", id.0),
        &cookie,
        Some(serde_json::json!({ "expected_rev": 0, "title": "Y", "config": {} })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{body}");

    // ...but it CAN always be deleted.
    let (st, _b) = do_json(
        &state,
        "DELETE",
        &format!("/admin/api/widgets/{}", id.0),
        &cookie,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::NO_CONTENT);
}

#[tokio::test]
async fn area_key_hygiene_is_enforced_on_create() {
    let tmp = tempfile::tempdir().unwrap();
    let (_store, state) = boot(tmp.path());
    seed_user(&_store, "ed", "hunter2hunter2", "editor").await;
    let cookie = login_cookie(&state, "ed").await;

    let too_long = "a".repeat(101);
    for bad in ["", "   ", too_long.as_str(), "café", "_other"] {
        let (st, body) = create_widget(&state, &cookie, bad, "text", None, None).await;
        assert_eq!(
            st,
            StatusCode::BAD_REQUEST,
            "area {bad:?} should be rejected: {body}"
        );
    }
    // `_inactive` is the ONE accepted `_`-prefixed key.
    let (st, body) = create_widget(&state, &cookie, "_inactive", "text", None, None).await;
    assert_eq!(st, StatusCode::OK, "{body}");
}

#[tokio::test]
async fn create_rejects_a_kind_outside_the_registry() {
    let tmp = tempfile::tempdir().unwrap();
    let (_store, state) = boot(tmp.path());
    seed_user(&_store, "ed", "hunter2hunter2", "editor").await;
    let cookie = login_cookie(&state, "ed").await;

    let (st, body) = create_widget(&state, &cookie, "sidebar", "not_a_real_kind", None, None).await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{body}");
}

#[tokio::test]
async fn title_over_the_length_cap_is_rejected_on_create_and_update() {
    let tmp = tempfile::tempdir().unwrap();
    let (_store, state) = boot(tmp.path());
    seed_user(&_store, "ed", "hunter2hunter2", "editor").await;
    let cookie = login_cookie(&state, "ed").await;

    let long_title = "x".repeat(201);
    let (st, body) =
        create_widget(&state, &cookie, "sidebar", "text", Some(&long_title), None).await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{body}");

    let (_st, created) = create_widget(&state, &cookie, "sidebar", "text", Some("ok"), None).await;
    let id = created["id"].as_u64().unwrap();
    let (st, body) = do_json(
        &state,
        "PUT",
        &format!("/admin/api/widgets/{id}"),
        &cookie,
        Some(serde_json::json!({ "expected_rev": 0, "title": long_title, "config": {} })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{body}");
}

/// A stored widget whose area the live theme no longer declares is surfaced as a
/// STRANDED area after the parking column (never hidden), so the admin can move it.
#[tokio::test]
async fn an_area_the_theme_does_not_declare_is_listed_as_stranded() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    seed_user(&store, "ed", "hunter2hunter2", "editor").await;
    let cookie = login_cookie(&state, "ed").await;
    seed_widget_direct(&store, "old-rail", 0, "text", "", serde_json::json!({})).await;

    let (st, dto) = do_json(&state, "GET", "/admin/api/widgets", &cookie, None).await;
    assert_eq!(st, StatusCode::OK, "{dto}");
    let areas = dto["areas"].as_array().unwrap();
    let keys: Vec<&str> = areas.iter().map(|a| a["key"].as_str().unwrap()).collect();
    assert_eq!(
        keys,
        ["footer", "sidebar", "_inactive", "old-rail"],
        "{dto}"
    );
    let stranded = areas.last().unwrap();
    assert_eq!(stranded["declared"], false);
    assert_eq!(stranded["system"], false);
}
