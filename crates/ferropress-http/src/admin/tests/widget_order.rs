//! Widgets: the order PUT (validation, concurrent adds, cross-area and inactive moves).

use super::*;

#[tokio::test]
async fn order_put_rejects_an_unknown_id() {
    let tmp = tempfile::tempdir().unwrap();
    let (_store, state) = boot(tmp.path());
    seed_user(&_store, "ed", "hunter2hunter2", "editor").await;
    let cookie = login_cookie(&state, "ed").await;

    let (st, body) = do_json(
        &state,
        "PUT",
        "/admin/api/widgets/order",
        &cookie,
        Some(serde_json::json!({ "sidebar": [999999] })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{body}");
}

/// The order PUT's third documented structural 400: an id listed more than
/// once ANYWHERE in the body — twice within one area, or once in each of two
/// areas (the ambiguous-destination shape) — is refused, and the refusal
/// applies nothing.
#[tokio::test]
async fn order_put_rejects_a_duplicated_id() {
    let tmp = tempfile::tempdir().unwrap();
    let (_store, state) = boot(tmp.path());
    seed_user(&_store, "ed", "hunter2hunter2", "editor").await;
    let cookie = login_cookie(&state, "ed").await;

    let (_st, w) = create_widget(&state, &cookie, "sidebar", "text", None, None).await;
    let w_id = w["id"].as_u64().unwrap();

    // Twice within one area.
    let (st, body) = do_json(
        &state,
        "PUT",
        "/admin/api/widgets/order",
        &cookie,
        Some(serde_json::json!({ "sidebar": [w_id, w_id] })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{body}");
    assert!(
        body["error"]
            .as_str()
            .unwrap_or_default()
            .contains("more than once"),
        "{body}"
    );

    // Once in each of two areas — the ambiguous-destination shape.
    let (st, body) = do_json(
        &state,
        "PUT",
        "/admin/api/widgets/order",
        &cookie,
        Some(serde_json::json!({ "sidebar": [w_id], "other": [w_id] })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{body}");

    // Neither refused write applied anything.
    let (_st, dto) = do_json(&state, "GET", "/admin/api/widgets", &cookie, None).await;
    let row = &dto["widgets"].as_array().unwrap()[0];
    assert_eq!(row["area"], "sidebar", "{dto}");
    assert_eq!(row["widget_order"], 0, "{dto}");
}

/// F4: two raw body keys that TRIM to the same area key must 400, not let the
/// later one silently overwrite the earlier one's list (which could strand a
/// legal move-in from an area neither raw key names).
#[tokio::test]
async fn order_put_rejects_a_post_trim_duplicate_area_key() {
    let tmp = tempfile::tempdir().unwrap();
    let (_store, state) = boot(tmp.path());
    seed_user(&_store, "ed", "hunter2hunter2", "editor").await;
    let cookie = login_cookie(&state, "ed").await;

    let (_st, a) = create_widget(&state, &cookie, "sidebar", "text", None, None).await;
    let (_st, b) = create_widget(&state, &cookie, "sidebar", "text", None, None).await;
    let a_id = a["id"].as_u64().unwrap();
    let b_id = b["id"].as_u64().unwrap();

    let (st, body) = do_json(
        &state,
        "PUT",
        "/admin/api/widgets/order",
        &cookie,
        Some(serde_json::json!({ "sidebar": [a_id], " sidebar": [b_id] })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{body}");
}

#[tokio::test]
async fn order_put_400s_when_a_listed_area_is_missing_a_current_member() {
    let tmp = tempfile::tempdir().unwrap();
    let (_store, state) = boot(tmp.path());
    seed_user(&_store, "ed", "hunter2hunter2", "editor").await;
    let cookie = login_cookie(&state, "ed").await;

    let (_st, a) = create_widget(&state, &cookie, "sidebar", "text", None, None).await;
    let (_st, b) = create_widget(&state, &cookie, "sidebar", "text", None, None).await;
    let a_id = a["id"].as_u64().unwrap();
    let b_id = b["id"].as_u64().unwrap();

    // Lists "sidebar" but omits `a` (currently at order 0) — as if the
    // client's view were stale. Listing `b` (not `a`) is deliberate: applying
    // this body would move `b` from order 1 to order 0, an OBSERVABLE change
    // — listing `a` instead would be a no-op even if wrongly applied (`a` is
    // already at order 0), making the "untouched" assertion below vacuous.
    let (st, body) = do_json(
        &state,
        "PUT",
        "/admin/api/widgets/order",
        &cookie,
        Some(serde_json::json!({ "sidebar": [b_id] })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{body}");

    let (_st, dto) = do_json(&state, "GET", "/admin/api/widgets", &cookie, None).await;
    let widgets = dto["widgets"].as_array().unwrap();
    let row = |id: u64| {
        widgets
            .iter()
            .find(|w| w["id"].as_u64().unwrap() == id)
            .unwrap()
    };
    assert_eq!(
        (row(a_id)["area"].clone(), row(a_id)["widget_order"].clone()),
        (serde_json::json!("sidebar"), serde_json::json!(0)),
        "the refused write must not have moved a: {dto}"
    );
    assert_eq!(
        (row(b_id)["area"].clone(), row(b_id)["widget_order"].clone()),
        (serde_json::json!("sidebar"), serde_json::json!(1)),
        "the refused write must not have moved b: {dto}"
    );
}

/// The concurrent-admin shape: admin 2's order-PUT body is built from a view
/// that predates admin 1's concurrent create of a third widget in the SAME
/// area — refused (400), never a silent delete of the widget admin 2 never saw.
#[tokio::test]
async fn order_put_catches_a_concurrent_add_rather_than_silently_dropping_it() {
    let tmp = tempfile::tempdir().unwrap();
    let (_store, state) = boot(tmp.path());
    seed_user(&_store, "ed", "hunter2hunter2", "editor").await;
    let cookie = login_cookie(&state, "ed").await;

    let (_st, a) = create_widget(&state, &cookie, "sidebar", "text", None, None).await;
    let (_st, b) = create_widget(&state, &cookie, "sidebar", "text", None, None).await;
    let a_id = a["id"].as_u64().unwrap();
    let b_id = b["id"].as_u64().unwrap();

    // Admin 2's body, captured from the two-widget view — BEFORE admin 1's
    // concurrent create below.
    let stale_order_body = serde_json::json!({ "sidebar": [b_id, a_id] });

    let (_st, c) = create_widget(&state, &cookie, "sidebar", "text", None, None).await;
    let c_id = c["id"].as_u64().unwrap();

    let (st, body) = do_json(
        &state,
        "PUT",
        "/admin/api/widgets/order",
        &cookie,
        Some(stale_order_body),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{body}");

    // Full untouched state, not just presence: applying the stale
    // `{"sidebar": [b_id, a_id]}` body would swap a/b's widget_order (a:0→1,
    // b:1→0) while leaving c's own (area, widget_order) alone — presence
    // checks alone can't tell a validate-before-apply refusal from a
    // fully-applied-then-400'd one, since this endpoint never deletes.
    let (_st, dto) = do_json(&state, "GET", "/admin/api/widgets", &cookie, None).await;
    let widgets = dto["widgets"].as_array().unwrap();
    let row = |id: u64| {
        widgets
            .iter()
            .find(|w| w["id"].as_u64().unwrap() == id)
            .unwrap()
    };
    assert_eq!(
        (row(a_id)["area"].clone(), row(a_id)["widget_order"].clone()),
        (serde_json::json!("sidebar"), serde_json::json!(0)),
        "the refused write must not have moved a: {dto}"
    );
    assert_eq!(
        (row(b_id)["area"].clone(), row(b_id)["widget_order"].clone()),
        (serde_json::json!("sidebar"), serde_json::json!(1)),
        "the refused write must not have moved b: {dto}"
    );
    assert_eq!(
        (row(c_id)["area"].clone(), row(c_id)["widget_order"].clone()),
        (serde_json::json!("sidebar"), serde_json::json!(2)),
        "the concurrently-created widget must survive the refused stale reorder untouched: {dto}"
    );
}

#[tokio::test]
async fn order_put_moves_across_areas_atomically_and_renumbers_both() {
    let tmp = tempfile::tempdir().unwrap();
    let (_store, state) = boot(tmp.path());
    seed_user(&_store, "ed", "hunter2hunter2", "editor").await;
    let cookie = login_cookie(&state, "ed").await;

    let (_st, a1) = create_widget(&state, &cookie, "a", "text", None, None).await;
    let (_st, a2) = create_widget(&state, &cookie, "a", "text", None, None).await;
    let (_st, b1) = create_widget(&state, &cookie, "b", "text", None, None).await;
    let a1_id = a1["id"].as_u64().unwrap();
    let a2_id = a2["id"].as_u64().unwrap();
    let b1_id = b1["id"].as_u64().unwrap();

    // Move a2 from "a" into "b" (ahead of b1), one body covering both areas.
    let (st, board) = do_json(
        &state,
        "PUT",
        "/admin/api/widgets/order",
        &cookie,
        Some(serde_json::json!({ "a": [a1_id], "b": [a2_id, b1_id] })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{board}");

    let rows = board.as_array().unwrap();
    let by_id = |id: u64| {
        rows.iter()
            .find(|w| w["id"].as_u64().unwrap() == id)
            .unwrap()
    };
    assert_eq!(by_id(a1_id)["area"], "a");
    assert_eq!(by_id(a1_id)["widget_order"], 0);
    assert_eq!(by_id(a2_id)["area"], "b");
    assert_eq!(by_id(a2_id)["widget_order"], 0);
    assert_eq!(by_id(b1_id)["area"], "b");
    assert_eq!(by_id(b1_id)["widget_order"], 1);
    assert_eq!(rows.len(), 3, "nothing lost: {board}");
}

#[tokio::test]
async fn order_put_moves_to_inactive_and_back() {
    let tmp = tempfile::tempdir().unwrap();
    let (_store, state) = boot(tmp.path());
    seed_user(&_store, "ed", "hunter2hunter2", "editor").await;
    let cookie = login_cookie(&state, "ed").await;

    let (_st, w) = create_widget(&state, &cookie, "sidebar", "text", None, None).await;
    let id = w["id"].as_u64().unwrap();

    let (st, board) = do_json(
        &state,
        "PUT",
        "/admin/api/widgets/order",
        &cookie,
        Some(serde_json::json!({ "sidebar": [], "_inactive": [id] })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{board}");
    let row = board
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"].as_u64().unwrap() == id)
        .unwrap();
    assert_eq!(row["area"], "_inactive");
    assert_eq!(row["widget_order"], 0);

    let (st, board) = do_json(
        &state,
        "PUT",
        "/admin/api/widgets/order",
        &cookie,
        Some(serde_json::json!({ "_inactive": [], "sidebar": [id] })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{board}");
    let row = board
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"].as_u64().unwrap() == id)
        .unwrap();
    assert_eq!(row["area"], "sidebar");
}
