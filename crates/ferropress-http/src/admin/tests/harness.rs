//! The harness: boot an app over a real embedded store, log in, and drive the real
//! router with JSON requests.

use super::*;

pub(super) const SECRET: &str = "test-admin-signing-secret";

pub(super) const TTL_MS: i64 = 60 * 60 * 1000; // 1h

pub(crate) fn boot(dir: &Path) -> (Arc<dyn RhypeStore>, AppState) {
    boot_over(dir, |store| store)
}

/// [`boot`], over `wrap` of the in-memory store (a test's store that watches or
/// steers what passes through it).
pub(crate) fn boot_over(
    dir: &Path,
    wrap: impl FnOnce(Arc<dyn RhypeStore>) -> Arc<dyn RhypeStore>,
) -> (Arc<dyn RhypeStore>, AppState) {
    let store: Arc<dyn RhypeStore> = wrap(Arc::new(
        EmbeddedStore::open_in_memory().expect("open in-memory store"),
    ));
    let blobs = Arc::new(LocalFsBlobStore::new(dir.join("blobs")));
    let theme = ferropress_serve::default_theme_handle().expect("theme");
    let admin = AdminConfig {
        signing_key: Arc::new(SigningKey::derive_from_secret(SECRET)),
        bundle_dir: None, // API tested without a built wasm bundle
        cookie_secure: false,
        session_ttl_ms: TTL_MS,
    };
    let state = AppState::new(Arc::clone(&store), blobs, theme).with_admin(admin);
    (store, state)
}

/// An app over an on-disk store in `dir/db`, so a test can close it and open it again.
pub(crate) fn boot_on_disk(dir: &Path) -> (Arc<dyn RhypeStore>, AppState) {
    let store: Arc<dyn RhypeStore> =
        Arc::new(EmbeddedStore::open(dir.join("db")).expect("open the on-disk store"));
    let blobs = Arc::new(LocalFsBlobStore::new(dir.join("blobs")));
    let theme = ferropress_serve::default_theme_handle().expect("theme");
    let admin = AdminConfig {
        signing_key: Arc::new(SigningKey::derive_from_secret(SECRET)),
        bundle_dir: None,
        cookie_secure: false,
        session_ttl_ms: TTL_MS,
    };
    let state = AppState::new(Arc::clone(&store), blobs, theme).with_admin(admin);
    (store, state)
}

/// Shut an app down, as a server does before its store can be opened again: let go of it,
/// then wait for its background work to (an upload's image sizes are made in a task that
/// holds the store after the upload has answered).
pub(crate) async fn shut_down(store: Arc<dyn RhypeStore>, state: AppState) {
    let held = Arc::downgrade(&store);
    drop(state);
    drop(store);
    let released = async {
        while held.strong_count() > 0 {
            tokio::time::sleep(std::time::Duration::from_millis(1)).await;
        }
    };
    tokio::time::timeout(std::time::Duration::from_secs(30), released)
        .await
        .expect("something still holds the store after 30 s");
}

/// POST /admin/api/posts (create) with the given cookie + JSON body; return
/// (status, body json).
pub(super) async fn do_create(
    state: &AppState,
    cookie: &str,
    body: serde_json::Value,
) -> (StatusCode, serde_json::Value) {
    let req = Request::builder()
        .method("POST")
        .uri("/admin/api/posts")
        .header(header::COOKIE, cookie)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    let resp = router(state.clone()).oneshot(req).await.unwrap();
    let status = resp.status();
    (status, to_json(resp).await)
}

/// A generic authenticated JSON request against the real router → (status, body json).
/// `body: None` sends an empty body (for GET/DELETE).
pub(super) async fn do_json(
    state: &AppState,
    method: &str,
    uri: &str,
    cookie: &str,
    body: Option<serde_json::Value>,
) -> (StatusCode, serde_json::Value) {
    let builder = Request::builder()
        .method(method)
        .uri(uri)
        .header(header::COOKIE, cookie);
    let req = match body {
        Some(j) => builder
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(j.to_string()))
            .unwrap(),
        None => builder.body(Body::empty()).unwrap(),
    };
    let resp = router(state.clone()).oneshot(req).await.unwrap();
    let status = resp.status();
    (status, to_json(resp).await)
}

/// POST /admin/api/login and return (status, set-cookie value, body json).
pub(crate) async fn do_login(
    state: &AppState,
    username: &str,
    password: &str,
) -> (StatusCode, Option<String>, serde_json::Value) {
    let req = Request::builder()
        .method("POST")
        .uri("/admin/api/login")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(
            serde_json::json!({ "username": username, "password": password }).to_string(),
        ))
        .unwrap();
    let resp = router(state.clone()).oneshot(req).await.unwrap();
    let status = resp.status();
    let cookie = resp
        .headers()
        .get(header::SET_COOKIE)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_owned());
    let body = to_json(resp).await;
    (status, cookie, body)
}

/// The `fp_session=…` name=value pair (first segment) from a Set-Cookie header, to
/// send back as a `Cookie` request header.
pub(super) fn session_pair(set_cookie: &str) -> String {
    set_cookie.split(';').next().unwrap().to_owned()
}

pub(super) async fn to_json(resp: axum::response::Response) -> serde_json::Value {
    let bytes = axum::body::to_bytes(resp.into_body(), 1 << 20)
        .await
        .unwrap();
    if bytes.is_empty() {
        serde_json::Value::Null
    } else {
        serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null)
    }
}

/// GET /admin/api/posts/{id} → (status, body).
pub(super) async fn do_get(
    state: &AppState,
    cookie: &str,
    id: u64,
) -> (StatusCode, serde_json::Value) {
    let req = Request::builder()
        .uri(format!("/admin/api/posts/{id}"))
        .header(header::COOKIE, cookie)
        .body(Body::empty())
        .unwrap();
    let resp = router(state.clone()).oneshot(req).await.unwrap();
    let status = resp.status();
    (status, to_json(resp).await)
}

pub(crate) async fn admin_cookie(state: &AppState, store: &Arc<dyn RhypeStore>) -> String {
    seed_user(store, "jane", "hunter2hunter2", "administrator").await;
    let (_, cookie, _) = do_login(state, "jane", "hunter2hunter2").await;
    session_pair(&cookie.unwrap())
}

/// Drive one admin request (optional JSON body) with a cookie; return (status, body json).
pub(super) async fn req(
    state: &AppState,
    method: &str,
    uri: &str,
    cookie: &str,
    body: Option<serde_json::Value>,
) -> (StatusCode, serde_json::Value) {
    let mut b = Request::builder()
        .method(method)
        .uri(uri)
        .header(header::COOKIE, cookie);
    let body = match body {
        Some(j) => {
            b = b.header(header::CONTENT_TYPE, "application/json");
            Body::from(j.to_string())
        }
        None => Body::empty(),
    };
    let resp = router(state.clone())
        .oneshot(b.body(body).unwrap())
        .await
        .unwrap();
    let status = resp.status();
    (status, to_json(resp).await)
}

/// Issue an authed admin request with an optional JSON body; return (status, json).
pub(crate) async fn send(
    state: &AppState,
    method: &str,
    uri: &str,
    cookie: &str,
    body: Option<serde_json::Value>,
) -> (StatusCode, serde_json::Value) {
    let mut b = Request::builder()
        .method(method)
        .uri(uri)
        .header(header::COOKIE, cookie);
    let body = match body {
        Some(j) => {
            b = b.header(header::CONTENT_TYPE, "application/json");
            Body::from(j.to_string())
        }
        None => Body::empty(),
    };
    let resp = router(state.clone())
        .oneshot(b.body(body).unwrap())
        .await
        .unwrap();
    let status = resp.status();
    (status, to_json(resp).await)
}

/// Log a seeded user in and return the ready-to-send `Cookie` header value.
pub(crate) async fn login_cookie(state: &AppState, slug: &str) -> String {
    let (status, cookie, body) = do_login(state, slug, "hunter2hunter2").await;
    assert_eq!(status, StatusCode::OK, "login body: {body}");
    session_pair(&cookie.expect("login sets a cookie"))
}
