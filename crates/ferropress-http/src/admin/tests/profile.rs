//! The profile contract: any role changes their own display name and password; a
//! password change needs the current one, keeps this session and ends the others.

use super::*;

const PW: &str = "hunter2hunter2";

async fn login_cookie(state: &AppState, slug: &str, password: &str) -> String {
    let (status, cookie, _) = do_login(state, slug, password).await;
    assert_eq!(status, StatusCode::OK, "login {slug}");
    session_pair(&cookie.unwrap())
}

/// PUT /admin/api/profile/password → (status, body, the new session cookie pair).
async fn change_password(
    state: &AppState,
    cookie: &str,
    current: &str,
    new: &str,
) -> (StatusCode, serde_json::Value, Option<String>) {
    let req = Request::builder()
        .method("PUT")
        .uri("/admin/api/profile/password")
        .header(header::COOKIE, cookie)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(
            serde_json::json!({ "current_password": current, "new_password": new }).to_string(),
        ))
        .unwrap();
    let resp = router(state.clone()).oneshot(req).await.unwrap();
    let status = resp.status();
    let cookie = resp
        .headers()
        .get(header::SET_COOKIE)
        .and_then(|v| v.to_str().ok())
        .map(session_pair);
    (status, to_json(resp).await, cookie)
}

#[tokio::test]
async fn any_role_renames_themselves() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot(dir.path());
    seed_user(&store, "sam", PW, "subscriber").await;
    let cookie = login_cookie(&state, "sam", PW).await;

    let (status, body) = do_json(
        &state,
        "PUT",
        "/admin/api/profile",
        &cookie,
        Some(serde_json::json!({ "display_name": "  Sam S.  " })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["user"]["display_name"], "Sam S.");
    let (_, me) = do_json(&state, "GET", "/admin/api/me", &cookie, None).await;
    assert_eq!(me["user"]["display_name"], "Sam S.");

    let (status, err) = do_json(
        &state,
        "PUT",
        "/admin/api/profile",
        &cookie,
        Some(serde_json::json!({ "display_name": " " })),
    )
    .await;
    assert_eq!(
        (status, err["field"].as_str()),
        (StatusCode::BAD_REQUEST, Some("display_name"))
    );
    let (status, _) = do_json(
        &state,
        "PUT",
        "/admin/api/profile",
        "",
        Some(serde_json::json!({ "display_name": "Nobody" })),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn a_password_change_needs_the_current_one_and_keeps_only_this_session() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state) = boot(dir.path());
    seed_user(&store, "ann", PW, "author").await;
    let here = login_cookie(&state, "ann", PW).await;
    let elsewhere = login_cookie(&state, "ann", PW).await;

    let (status, err, cookie) =
        change_password(&state, &here, "wrong-password", "new-pass-123").await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(err["field"], "current_password");
    assert!(cookie.is_none());
    let (status, err, _) = change_password(&state, &here, PW, "short").await;
    assert_eq!(
        (status, err["field"].as_str()),
        (StatusCode::BAD_REQUEST, Some("new_password"))
    );
    assert_eq!(
        do_json(&state, "GET", "/admin/api/me", &elsewhere, None)
            .await
            .0,
        StatusCode::OK
    );

    let (status, _, fresh) = change_password(&state, &here, PW, "new-pass-123").await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let fresh = fresh.expect("a fresh session cookie");
    assert_eq!(
        do_json(&state, "GET", "/admin/api/me", &fresh, None)
            .await
            .0,
        StatusCode::OK
    );
    for old in [&here, &elsewhere] {
        assert_eq!(
            do_json(&state, "GET", "/admin/api/me", old, None).await.0,
            StatusCode::UNAUTHORIZED
        );
    }
    assert_eq!(
        do_login(&state, "ann", "new-pass-123").await.0,
        StatusCode::OK
    );
}
