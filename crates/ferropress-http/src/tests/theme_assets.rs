//! Theme static assets (`GET /_fp/theme/{id}/{version}/{*path}`) through the real router:
//! bytes and headers, conditional requests, stale versions, and every way a path could try to
//! reach a file the theme loader did not admit.

use axum::http::{HeaderMap, Method};

use super::*;

/// A themes dir holding theme `aurora` with `assets/css/site.css`, a hidden file, and a
/// manifest next to its assets (what a traversal would aim for).
fn themes_dir(root: &Path) -> PathBuf {
    let themes = root.join("themes");
    let theme = themes.join("aurora");
    std::fs::create_dir_all(theme.join("assets/css")).unwrap();
    std::fs::write(theme.join("theme.toml"), "id = \"aurora\"\n").unwrap();
    std::fs::write(
        theme.join("base.html"),
        "<link rel=\"stylesheet\" href=\"{{ asset_url('css/site.css') }}\">{% block main %}{% endblock %}",
    )
    .unwrap();
    for name in ["single.html", "home.html", "page-wide.html"] {
        std::fs::write(
            theme.join(name),
            "{% extends \"base.html\" %}{% block main %}x{% endblock %}",
        )
        .unwrap();
    }
    std::fs::write(theme.join("assets/css/site.css"), "body{color:red}").unwrap();
    std::fs::write(theme.join("assets/.env"), "SECRET=1").unwrap();
    themes
}

/// App state framing pages with theme `aurora` from [`themes_dir`].
fn themed_state(root: &Path) -> AppState {
    let registry = ferropress_serve::ThemeRegistry::load_dir(&themes_dir(root));
    let theme = ferropress_serve::ThemeHandle::new(registry, "aurora").expect("theme builds");
    let store: Arc<dyn RhypeStore> =
        Arc::new(EmbeddedStore::open_in_memory().expect("open in-memory store"));
    AppState::new(
        store,
        Arc::new(LocalFsBlobStore::new(root.join("blobs"))),
        theme,
    )
}

/// Send `method path` with `headers` → (status, headers, body).
async fn send(
    state: &AppState,
    method: Method,
    path: &str,
    headers: &[(header::HeaderName, &str)],
) -> (StatusCode, HeaderMap, Vec<u8>) {
    let mut request = Request::builder().method(method).uri(path);
    for (name, value) in headers {
        request = request.header(name, *value);
    }
    let response = router(state.clone())
        .oneshot(request.body(Body::empty()).expect("request builds"))
        .await
        .expect("router is infallible");
    let status = response.status();
    let headers = response.headers().clone();
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("body collects");
    (status, headers, body.to_vec())
}

fn get_header(headers: &HeaderMap, name: header::HeaderName) -> &str {
    headers
        .get(&name)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_else(|| panic!("missing {name}: {headers:?}"))
}

/// The current `css/site.css` URL.
fn stylesheet_url(state: &AppState) -> String {
    let (version, _) = state
        .theme
        .asset("aurora", "css/site.css")
        .expect("shipped");
    format!("/_fp/theme/aurora/{version}/css/site.css")
}

#[tokio::test]
async fn a_current_asset_is_served_immutable_with_type_and_etag() {
    let tmp = tempfile::tempdir().unwrap();
    let state = themed_state(tmp.path());
    let url = stylesheet_url(&state);

    let (status, headers, body) = send(&state, Method::GET, &url, &[]).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, b"body{color:red}");
    assert_eq!(
        get_header(&headers, header::CONTENT_TYPE),
        "text/css; charset=utf-8"
    );
    assert_eq!(
        get_header(&headers, header::CACHE_CONTROL),
        "public, max-age=31536000, immutable"
    );
    assert_eq!(
        get_header(&headers, header::X_CONTENT_TYPE_OPTIONS),
        "nosniff"
    );
    let etag = get_header(&headers, header::ETAG).to_owned();

    // A revalidation with the ETag answers 304 with no body.
    let (status, headers, body) =
        send(&state, Method::GET, &url, &[(header::IF_NONE_MATCH, &etag)]).await;
    assert_eq!(status, StatusCode::NOT_MODIFIED);
    assert!(body.is_empty());
    assert_eq!(get_header(&headers, header::ETAG), etag);

    // A different ETag gets the bytes again.
    let (status, ..) = send(
        &state,
        Method::GET,
        &url,
        &[(header::IF_NONE_MATCH, "\"other\"")],
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    // HEAD answers the headers without the body.
    let (status, headers, body) = send(&state, Method::HEAD, &url, &[]).await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.is_empty());
    assert_eq!(get_header(&headers, header::ETAG), etag);
}

#[tokio::test]
async fn a_stale_version_gets_the_current_file_but_is_never_cached() {
    let tmp = tempfile::tempdir().unwrap();
    let state = themed_state(tmp.path());
    let (status, headers, body) = send(
        &state,
        Method::GET,
        "/_fp/theme/aurora/0000000000000000/css/site.css",
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, b"body{color:red}");
    assert_eq!(get_header(&headers, header::CACHE_CONTROL), "no-cache");
}

#[tokio::test]
async fn the_page_links_the_hashed_stylesheet_url() {
    let tmp = tempfile::tempdir().unwrap();
    let state = themed_state(tmp.path());
    let (version, _) = state.theme.asset("aurora", "css/site.css").unwrap();
    // `/` is the front page: an empty galley framed by the theme's base.
    let (status, html) = get(&state, "/").await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        html.contains(&format!(
            "href=\"/_fp/theme/aurora/{version}/css/site.css\""
        )),
        "{html}"
    );
}

#[tokio::test]
async fn nothing_outside_the_admitted_assets_is_reachable() {
    let tmp = tempfile::tempdir().unwrap();
    let state = themed_state(tmp.path());
    let (version, _) = state.theme.asset("aurora", "css/site.css").unwrap();
    let base = format!("/_fp/theme/aurora/{version}");
    for path in [
        format!("{base}/../theme.toml"),
        format!("{base}/..%2Ftheme.toml"),
        format!("{base}/%2e%2e/theme.toml"),
        format!("{base}/css/../../theme.toml"),
        format!("{base}/.env"),
        format!("{base}/%2Eenv"),
        format!("{base}/base.html"),
        format!("{base}/css/missing.css"),
        format!("{base}/"),
        "/_fp/theme/ghost/0/css/site.css".to_owned(),
        format!(
            "/_fp/theme/{}/{version}/css/site.css",
            ferropress_render_form::DEFAULT_THEME
        ),
    ] {
        let (status, _, body) = send(&state, Method::GET, &path, &[]).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{path}");
        let body = String::from_utf8_lossy(&body);
        assert!(
            !body.contains("SECRET") && !body.contains("aurora\""),
            "{path}: {body}"
        );
    }
}

#[tokio::test]
async fn a_theme_loaded_from_memory_is_framed_and_serves_its_assets() {
    use ferropress_serve::themes::files::ThemeFiles;
    // The same theme as [`themes_dir`], but as bytes in memory: no folder is ever read.
    let mut files = std::collections::BTreeMap::new();
    files.insert("theme.toml".to_owned(), b"id = \"aurora\"\n".to_vec());
    files.insert(
        "base.html".to_owned(),
        b"<link rel=\"stylesheet\" href=\"{{ asset_url('css/site.css') }}\">{% block main %}{% endblock %}"
            .to_vec(),
    );
    for name in ["single.html", "home.html", "page-wide.html"] {
        files.insert(
            name.to_owned(),
            b"{% extends \"base.html\" %}{% block main %}x{% endblock %}".to_vec(),
        );
    }
    files.insert(
        "assets/css/site.css".to_owned(),
        b"body{color:red}".to_vec(),
    );
    let mut registry = ferropress_serve::ThemeRegistry::builtin();
    registry
        .insert_files(ThemeFiles::new(files).expect("a valid tree"))
        .expect("loads");
    let tmp = tempfile::tempdir().unwrap();
    let state = AppState::new(
        Arc::new(EmbeddedStore::open_in_memory().expect("open in-memory store")),
        Arc::new(LocalFsBlobStore::new(tmp.path().join("blobs"))),
        ferropress_serve::ThemeHandle::new(registry, "aurora").expect("theme builds"),
    );

    let url = stylesheet_url(&state);
    let (status, html) = get(&state, "/").await;
    assert_eq!(status, StatusCode::OK);
    assert!(html.contains(&format!("href=\"{url}\"")), "{html}");

    let (status, headers, body) = send(&state, Method::GET, &url, &[]).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, b"body{color:red}");
    assert_eq!(
        get_header(&headers, header::CONTENT_TYPE),
        "text/css; charset=utf-8"
    );
    assert_eq!(
        get_header(&headers, header::CACHE_CONTROL),
        "public, max-age=31536000, immutable"
    );

    // Byte-identical to the same theme read from a folder: same version, same URL.
    let from_disk = themed_state(tmp.path());
    assert_eq!(stylesheet_url(&from_disk), url);
}
