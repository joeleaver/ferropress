//! Unanswered requests, through the real router: the canonical admin URL, the themed public
//! 404, JSON errors under the machine APIs, and 405s in each namespace's format.

use axum::http::{HeaderMap, Method};
use ferropress_auth::SigningKey;
use ferropress_render_form::SiteSettings;
use ferropress_serve::SettingsHandle;

use super::redirects::seed_redirect;
use super::*;
use crate::admin::AdminConfig;

const SITE_TITLE: &str = "Error Page Test Site";

/// A booted state with a known site title, so a test can tell the theme's chrome rendered.
fn boot_titled(dir: &Path) -> AppState {
    let (_store, state) = boot_state(dir);
    state.with_settings(SettingsHandle::new(SiteSettings {
        title: SITE_TITLE.to_owned(),
        ..SiteSettings::default()
    }))
}

/// The same state with the admin API mounted and, when `bundle_dir` is set, the SPA shell.
fn with_admin(state: AppState, bundle_dir: Option<PathBuf>) -> AppState {
    state.with_admin(AdminConfig {
        signing_key: Arc::new(SigningKey::derive_from_secret("error-pages-test-secret")),
        bundle_dir,
        cookie_secure: false,
        session_ttl_ms: 60 * 60 * 1000,
    })
}

/// Send one bodyless request through the real router; return (status, headers, body).
async fn send(state: &AppState, method: Method, path: &str) -> (StatusCode, HeaderMap, String) {
    let request = Request::builder()
        .method(method)
        .uri(path)
        .body(Body::empty())
        .expect("request builds");
    let response = router(state.clone())
        .oneshot(request)
        .await
        .expect("router is infallible");
    let status = response.status();
    let headers = response.headers().clone();
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("response body collects");
    (
        status,
        headers,
        String::from_utf8(bytes.to_vec()).expect("utf-8 body"),
    )
}

fn header_str(headers: &HeaderMap, name: header::HeaderName) -> &str {
    headers
        .get(name)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
}

/// Assert a response is the JSON `{"error": message}` body with `status`.
fn assert_json_error(
    (status, headers, body): (StatusCode, HeaderMap, String),
    want: StatusCode,
    message: &str,
) {
    assert_eq!(status, want, "body was:\n{body}");
    assert!(
        header_str(&headers, header::CONTENT_TYPE).starts_with("application/json"),
        "API errors must be JSON; headers={headers:?}"
    );
    let json: serde_json::Value = serde_json::from_str(&body).expect("JSON error body");
    assert_eq!(json, serde_json::json!({ "error": message }));
}

#[tokio::test]
async fn admin_trailing_slash_redirects_to_the_canonical_admin_url() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let bundle = tmp.path().join("admin-bundle");
    std::fs::create_dir_all(&bundle).expect("bundle dir");
    let state = with_admin(boot_titled(tmp.path()), Some(bundle));

    let (status, headers, _) = send(&state, Method::GET, "/admin/").await;
    assert_eq!(status, StatusCode::MOVED_PERMANENTLY, "/admin/ must 301");
    assert_eq!(header_str(&headers, header::LOCATION), "/admin");

    // The query string survives the hop.
    let (status, headers, _) = send(&state, Method::GET, "/admin/?from=bookmark").await;
    assert_eq!(status, StatusCode::MOVED_PERMANENTLY);
    assert_eq!(
        header_str(&headers, header::LOCATION),
        "/admin?from=bookmark"
    );

    // A present-but-empty query (`?` alone) carries nothing: no stray trailing `?`.
    let (status, headers, _) = send(&state, Method::GET, "/admin/?").await;
    assert_eq!(status, StatusCode::MOVED_PERMANENTLY);
    assert_eq!(header_str(&headers, header::LOCATION), "/admin");

    // The canonical URL serves the SPA shell itself.
    let (status, _, body) = send(&state, Method::GET, "/admin").await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        body.contains("/_fp/admin/ferropress_admin.js"),
        "/admin serves the shell; body was:\n{body}"
    );
}

#[tokio::test]
async fn admin_trailing_slash_does_not_redirect_without_an_admin_shell() {
    // With no built bundle there is no `/admin` to send anyone to: `/admin/` is an ordinary
    // miss, never a redirect to another 404.
    let tmp = tempfile::tempdir().expect("tempdir");
    let state = with_admin(boot_titled(tmp.path()), None);
    let (status, headers, body) = send(&state, Method::GET, "/admin/").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert!(headers.get(header::LOCATION).is_none());
    assert!(body.contains(ferropress_serve::NOT_FOUND_TITLE));
}

#[tokio::test]
async fn an_unknown_public_path_renders_the_themed_404_page() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let state = boot_titled(tmp.path());

    for method in [Method::GET, Method::HEAD] {
        let (status, headers, _) = send(&state, method.clone(), "/no-such-page").await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{method} of a miss is a 404");
        assert!(
            header_str(&headers, header::CONTENT_TYPE).starts_with("text/html"),
            "{method}: the 404 is an HTML page; headers={headers:?}"
        );
    }

    let (_, _, body) = send(&state, Method::GET, "/no-such-page").await;
    // The built-in theme's chrome framed it: its masthead nameplate carrying the live site
    // title, and its search box: keyword search answers on every store, the embedded one
    // included.
    assert!(
        body.contains("class=\"nameplate\"") && body.contains(SITE_TITLE),
        "the 404 is framed by the theme's masthead; body was:\n{body}"
    );
    assert!(body.contains("id=\"fp-search\""), "body was:\n{body}");
    // Its own content: the heading, the requested path, and a way home.
    assert!(body.contains(&format!("<title>Page not found — {SITE_TITLE}</title>")));
    assert!(
        body.contains("<code>&#x2f;no-such-page</code>"),
        "body was:\n{body}"
    );
    assert!(body.contains("href=\"/\""));
    // A miss is never indexable, and it mounts no comments island (there is no post).
    assert!(body.contains("<meta name=\"robots\" content=\"noindex, nofollow\">"));
    assert!(!body.contains("fp-comments"), "body was:\n{body}");
}

#[tokio::test]
async fn a_dead_media_link_renders_the_themed_404_page() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let state = boot_titled(tmp.path());
    let path = format!(
        "{}00000000-0000-4000-8000-000000000000",
        ferropress_core::MEDIA_URL_PREFIX
    );
    let (status, headers, body) = send(&state, Method::GET, &path).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert!(header_str(&headers, header::CONTENT_TYPE).starts_with("text/html"));
    assert!(
        body.contains("class=\"nameplate\"") && body.contains(ferropress_serve::NOT_FOUND_TITLE),
        "body was:\n{body}"
    );
}

#[tokio::test]
async fn a_redirected_path_still_answers_405_to_a_post() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, state) = boot_state(tmp.path());
    seed_redirect(&store, "/about", "/company").await;
    let redirects = ferropress_serve::RedirectHandle::new(
        ferropress_serve::load_redirects(&store)
            .await
            .expect("load redirects"),
    );
    let state = state.with_redirects(redirects);
    let (status, headers, _) = send(&state, Method::POST, "/about").await;
    assert_eq!(status, StatusCode::METHOD_NOT_ALLOWED);
    assert!(headers.get(header::LOCATION).is_none());
    // The read still forwards.
    let (status, headers, _) = send(&state, Method::GET, "/about").await;
    assert_eq!(status, StatusCode::MOVED_PERMANENTLY);
    assert_eq!(header_str(&headers, header::LOCATION), "/company");
}

#[tokio::test]
async fn unknown_api_paths_answer_json_404s() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let state = with_admin(boot_titled(tmp.path()), None);

    assert_json_error(
        send(&state, Method::GET, "/api/no-such-endpoint").await,
        StatusCode::NOT_FOUND,
        "not found",
    );
    assert_json_error(
        send(&state, Method::GET, "/admin/api/no-such-endpoint").await,
        StatusCode::NOT_FOUND,
        "not found",
    );
    // Any method: an unknown API path is a 404, not a page-style 405.
    assert_json_error(
        send(&state, Method::POST, "/admin/api/no/such/thing").await,
        StatusCode::NOT_FOUND,
        "not found",
    );
    assert_json_error(
        send(&state, Method::GET, "/admin/api").await,
        StatusCode::NOT_FOUND,
        "not found",
    );
}

#[tokio::test]
async fn a_wrong_method_answers_405_in_the_namespaces_format() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let state = with_admin(boot_titled(tmp.path()), None);

    // A routed admin-API path: JSON, and `Allow` still names the method that works.
    let response = send(&state, Method::DELETE, "/admin/api/login").await;
    assert_eq!(header_str(&response.1, header::ALLOW), "POST");
    assert_json_error(
        response,
        StatusCode::METHOD_NOT_ALLOWED,
        "method not allowed",
    );

    // A routed island-API path: JSON too.
    let response = send(&state, Method::DELETE, "/api/search").await;
    assert!(header_str(&response.1, header::ALLOW).contains("GET"));
    assert_json_error(
        response,
        StatusCode::METHOD_NOT_ALLOWED,
        "method not allowed",
    );

    // A routed public path (the RSS feed): an HTML page, not an empty body.
    let (status, headers, body) = send(&state, Method::POST, "/feed.xml").await;
    assert_eq!(status, StatusCode::METHOD_NOT_ALLOWED);
    assert!(header_str(&headers, header::ALLOW).contains("GET"));
    assert!(header_str(&headers, header::CONTENT_TYPE).starts_with("text/html"));
    assert!(
        body.contains("<h1>Method not allowed</h1>") && body.contains(SITE_TITLE),
        "body was:\n{body}"
    );

    // A page path: pages are read-only, so a POST is a 405 naming GET and HEAD — never the
    // page itself, and never a 404.
    let (status, headers, body) = send(&state, Method::POST, "/").await;
    assert_eq!(status, StatusCode::METHOD_NOT_ALLOWED);
    assert_eq!(header_str(&headers, header::ALLOW), "GET, HEAD");
    assert!(
        body.contains("<h1>Method not allowed</h1>"),
        "body was:\n{body}"
    );
}

#[tokio::test]
async fn a_public_500_is_an_html_page_that_leaks_nothing() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let state = boot_titled(tmp.path());
    let response = crate::error_pages::page_server_error(&state);
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
    assert!(header_str(response.headers(), header::CONTENT_TYPE).starts_with("text/html"));
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("body");
    let body = String::from_utf8(bytes.to_vec()).expect("utf-8");
    assert!(body.contains("<h1>Something went wrong</h1>") && body.contains(SITE_TITLE));
}
