//! Site settings (GET/PUT /admin/api/settings — ManageSettings).

use super::*;

/// GET /admin/api/settings → (status, body).
async fn do_get_settings(state: &AppState, cookie: &str) -> (StatusCode, serde_json::Value) {
    let req = Request::builder()
        .uri("/admin/api/settings")
        .header(header::COOKIE, cookie)
        .body(Body::empty())
        .unwrap();
    let resp = router(state.clone()).oneshot(req).await.unwrap();
    let status = resp.status();
    (status, to_json(resp).await)
}

/// PUT /admin/api/settings with `{ "values": … }` → (status, body).
async fn do_put_settings(
    state: &AppState,
    cookie: &str,
    values: serde_json::Value,
) -> (StatusCode, serde_json::Value) {
    let req = Request::builder()
        .method("PUT")
        .uri("/admin/api/settings")
        .header(header::COOKIE, cookie)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(
            serde_json::json!({ "values": values }).to_string(),
        ))
        .unwrap();
    let resp = router(state.clone()).oneshot(req).await.unwrap();
    let status = resp.status();
    (status, to_json(resp).await)
}

#[tokio::test]
async fn settings_get_returns_schema_and_defaults() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    seed_user(&store, "jane", "hunter2hunter2", "administrator").await;
    let (_, cookie, _) = do_login(&state, "jane", "hunter2hunter2").await;
    let cookie = session_pair(&cookie.unwrap());

    let (status, body) = do_get_settings(&state, &cookie).await;
    assert_eq!(status, StatusCode::OK, "settings body: {body}");
    // The declarative schema is shipped (sections with fields)...
    assert!(body["schema"]["sections"].is_array());
    assert!(
        body["schema"]["sections"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["id"] == "identity"),
        "schema must carry the identity section: {body}"
    );
    // ...and every key has a value seeded from its default (no rows stored yet).
    assert_eq!(body["values"]["reading.posts_per_page"], 10);
    assert_eq!(body["values"]["reading.search_engine_visible"], true);
    assert_eq!(body["values"]["reading.date_archives"], true);
    assert_eq!(body["values"]["reading.author_archives"], true);
    assert_eq!(body["values"]["site.timezone"], "UTC");
    assert_eq!(body["values"]["site.title"], "");
}

#[tokio::test]
async fn settings_put_persists_and_get_reflects() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    seed_user(&store, "jane", "hunter2hunter2", "administrator").await;
    let (_, cookie, _) = do_login(&state, "jane", "hunter2hunter2").await;
    let cookie = session_pair(&cookie.unwrap());

    let (status, body) = do_put_settings(
        &state,
        &cookie,
        serde_json::json!({
            "site.title": "The Foundry",
            "site.url": "https://foundry.example",
            "reading.posts_per_page": 25,
            "reading.search_engine_visible": false,
            "reading.date_archives": false,
            "reading.author_archives": false,
            "site.date_format": "Y-m-d",
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "put body: {body}");
    // The PUT response already reflects the new values (client re-syncs from it).
    assert_eq!(body["values"]["site.title"], "The Foundry");
    assert_eq!(body["values"]["reading.posts_per_page"], 25);
    assert_eq!(body["values"]["reading.search_engine_visible"], false);
    assert_eq!(body["values"]["reading.date_archives"], false);
    assert_eq!(body["values"]["reading.author_archives"], false);

    // A fresh GET reads them back from the store.
    let (_, got) = do_get_settings(&state, &cookie).await;
    assert_eq!(got["values"]["site.title"], "The Foundry");
    assert_eq!(got["values"]["site.url"], "https://foundry.example");
    assert_eq!(got["values"]["site.date_format"], "Y-m-d");

    // Directly in the store: exactly ONE Setting row per key, value JSON-encoded as
    // a String, autoload set (no duplicate rows accumulated across the two writes).
    let rows = store
        .filter(ferropress_core::query::FilterSpec {
            type_name: TypeName::from(SETTING_TYPE),
            field: "key".to_owned(),
            op: ferropress_core::query::Compare::Eq,
            value: Value::String("site.title".to_owned()),
            limit: Some(10),
        })
        .await
        .unwrap();
    assert_eq!(rows.len(), 1, "one Setting row per key, not accumulating");
    assert!(
        matches!(rows[0].get("value"), Some(Value::String(s)) if s == "\"The Foundry\""),
        "value is stored as a JSON-encoded String: {:?}",
        rows[0].get("value")
    );
    assert!(matches!(rows[0].get("autoload"), Some(Value::Bool(true))));

    // A second PUT of the same key updates in place (still one row).
    let _ = do_put_settings(
        &state,
        &cookie,
        serde_json::json!({ "site.title": "Reforged" }),
    )
    .await;
    let rows = store
        .filter(ferropress_core::query::FilterSpec {
            type_name: TypeName::from(SETTING_TYPE),
            field: "key".to_owned(),
            op: ferropress_core::query::Compare::Eq,
            value: Value::String("site.title".to_owned()),
            limit: Some(10),
        })
        .await
        .unwrap();
    assert_eq!(rows.len(), 1, "an update must not create a second row");
}

#[tokio::test]
async fn settings_put_rejects_invalid_values() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    seed_user(&store, "jane", "hunter2hunter2", "administrator").await;
    let (_, cookie, _) = do_login(&state, "jane", "hunter2hunter2").await;
    let cookie = session_pair(&cookie.unwrap());

    // A javascript: URL is rejected by the shared href policy → 400, nothing stored.
    let (status, _) = do_put_settings(
        &state,
        &cookie,
        serde_json::json!({ "site.url": "javascript:alert(1)" }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "unsafe URL must 400");

    // An out-of-vocabulary select value is rejected.
    let (status, _) = do_put_settings(
        &state,
        &cookie,
        serde_json::json!({ "site.timezone": "Mars/Olympus" }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "bad option must 400");

    // Nothing was persisted for the rejected keys (a fresh GET still shows defaults).
    let (_, got) = do_get_settings(&state, &cookie).await;
    assert_eq!(got["values"]["site.url"], "");
    assert_eq!(got["values"]["site.timezone"], "UTC");
}

#[tokio::test]
async fn settings_put_ignores_unknown_keys() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    seed_user(&store, "jane", "hunter2hunter2", "administrator").await;
    let (_, cookie, _) = do_login(&state, "jane", "hunter2hunter2").await;
    let cookie = session_pair(&cookie.unwrap());

    // A key the schema doesn't declare is silently dropped, not persisted.
    let (status, _) = do_put_settings(
        &state,
        &cookie,
        serde_json::json!({ "site.title": "ok", "evil.injected": "payload" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let rows = store
        .filter(ferropress_core::query::FilterSpec {
            type_name: TypeName::from(SETTING_TYPE),
            field: "key".to_owned(),
            op: ferropress_core::query::Compare::Eq,
            value: Value::String("evil.injected".to_owned()),
            limit: Some(1),
        })
        .await
        .unwrap();
    assert!(rows.is_empty(), "an unknown key must never be persisted");
}

#[tokio::test]
async fn settings_require_manage_settings_capability() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    // An editor is high-privilege for content but LACKS ManageSettings (admin-only).
    seed_user(&store, "ed", "hunter2hunter2", "editor").await;
    let (_, cookie, _) = do_login(&state, "ed", "hunter2hunter2").await;
    let cookie = session_pair(&cookie.unwrap());

    let (get_status, _) = do_get_settings(&state, &cookie).await;
    assert_eq!(
        get_status,
        StatusCode::FORBIDDEN,
        "editor cannot read settings"
    );
    let (put_status, _) =
        do_put_settings(&state, &cookie, serde_json::json!({ "site.title": "nope" })).await;
    assert_eq!(
        put_status,
        StatusCode::FORBIDDEN,
        "editor cannot write settings"
    );

    // No session at all → 401.
    let req = Request::builder()
        .uri("/admin/api/settings")
        .body(Body::empty())
        .unwrap();
    assert_eq!(
        router(state).oneshot(req).await.unwrap().status(),
        StatusCode::UNAUTHORIZED
    );
}
