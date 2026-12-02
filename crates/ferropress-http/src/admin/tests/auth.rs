//! Login, logout, the session gate (401) and the capability gate (403).

use super::*;

#[tokio::test]
async fn login_then_me_roundtrips_with_the_cookie() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    seed_user(&store, "jane", "hunter2hunter2", "administrator").await;

    let (status, cookie, body) = do_login(&state, "jane", "hunter2hunter2").await;
    assert_eq!(status, StatusCode::OK, "login body: {body}");
    let cookie = cookie.expect("login sets a cookie");
    assert!(cookie.contains("fp_session="), "cookie: {cookie}");
    assert!(cookie.contains("HttpOnly") && cookie.contains("SameSite=Strict"));
    assert!(
        !cookie.contains("Secure"),
        "cookie_secure=false omits Secure"
    );
    assert_eq!(body["user"]["username"], "jane");
    assert_eq!(body["user"]["role"], "administrator");

    // GET /admin/api/me with the cookie returns the same user.
    let req = Request::builder()
        .uri("/admin/api/me")
        .header(header::COOKIE, session_pair(&cookie))
        .body(Body::empty())
        .unwrap();
    let resp = router(state).oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let me = to_json(resp).await;
    assert_eq!(me["user"]["username"], "jane");
}

#[tokio::test]
async fn login_is_uniform_401_for_bad_password_and_unknown_user() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    seed_user(&store, "jane", "hunter2hunter2", "administrator").await;

    let (bad_pw, _, _) = do_login(&state, "jane", "wrong").await;
    assert_eq!(bad_pw, StatusCode::UNAUTHORIZED);

    let (unknown, cookie, _) = do_login(&state, "nobody", "whatever").await;
    assert_eq!(unknown, StatusCode::UNAUTHORIZED);
    assert!(
        cookie.is_none(),
        "a failed login must not set a session cookie"
    );
}

#[tokio::test]
async fn guarded_routes_reject_without_a_session() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    seed_post(&store, "hello", Status::Published).await;

    for (method, uri) in [
        ("GET", "/admin/api/posts"),
        ("GET", "/admin/api/me"),
        ("GET", "/admin/api/posts/1"),
    ] {
        let req = Request::builder()
            .method(method)
            .uri(uri)
            .body(Body::empty())
            .unwrap();
        let resp = router(state.clone()).oneshot(req).await.unwrap();
        assert_eq!(resp.status(), StatusCode::UNAUTHORIZED, "{method} {uri}");
    }

    // A forged/garbage cookie is also rejected.
    let req = Request::builder()
        .uri("/admin/api/posts")
        .header(header::COOKIE, "fp_session=not.a.valid.token")
        .body(Body::empty())
        .unwrap();
    let resp = router(state).oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn low_role_session_is_forbidden_from_posts() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    // A subscriber authenticates fine but lacks EditOthersContent.
    seed_user(&store, "sam", "passwordpassword", "subscriber").await;

    let (status, cookie, _) = do_login(&state, "sam", "passwordpassword").await;
    assert_eq!(status, StatusCode::OK);
    let cookie = session_pair(&cookie.unwrap());

    // me works (valid session)...
    let req = Request::builder()
        .uri("/admin/api/me")
        .header(header::COOKIE, &cookie)
        .body(Body::empty())
        .unwrap();
    assert_eq!(
        router(state.clone()).oneshot(req).await.unwrap().status(),
        StatusCode::OK
    );

    // ...but listing posts is forbidden.
    let req = Request::builder()
        .uri("/admin/api/posts")
        .header(header::COOKIE, &cookie)
        .body(Body::empty())
        .unwrap();
    assert_eq!(
        router(state).oneshot(req).await.unwrap().status(),
        StatusCode::FORBIDDEN
    );
}

#[tokio::test]
async fn logout_clears_the_cookie() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    seed_user(&store, "jane", "hunter2hunter2", "administrator").await;
    let (_, cookie, _) = do_login(&state, "jane", "hunter2hunter2").await;
    let cookie = session_pair(&cookie.unwrap());

    let req = Request::builder()
        .method("POST")
        .uri("/admin/api/logout")
        .header(header::COOKIE, cookie)
        .body(Body::empty())
        .unwrap();
    let resp = router(state).oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let cleared = resp
        .headers()
        .get(header::SET_COOKIE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default();
    assert!(
        cleared.contains("fp_session=;") && cleared.contains("Max-Age=0"),
        "logout must clear the cookie: {cleared}"
    );
}
