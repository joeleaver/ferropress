//! `robots.txt` and the XML sitemap through the real router: content types, the hidden-site
//! 404, part routing, and that the `sitemap-{file}` route never shadows a post's slug.

use ferropress_render_form::SiteSettings;
use ferropress_serve::SettingsHandle;

use super::*;

/// GET `path` with a `Host` header; returns (status, content type, body).
async fn fetch(state: &AppState, path: &str) -> (StatusCode, Option<String>, String) {
    let request = Request::builder()
        .uri(path)
        .header(header::HOST, "press.example")
        .body(Body::empty())
        .expect("request builds");
    let response = router(state.clone())
        .oneshot(request)
        .await
        .expect("router is infallible");
    let status = response.status();
    let content_type = response
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("response body collects");
    (
        status,
        content_type,
        String::from_utf8(bytes.to_vec()).expect("utf-8"),
    )
}

fn hidden() -> SettingsHandle {
    SettingsHandle::new(SiteSettings {
        search_engine_visible: false,
        ..SiteSettings::defaults()
    })
}

#[tokio::test]
async fn robots_points_at_the_sitemap_and_a_hidden_site_disallows_everything() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (_store, state) = boot_state(tmp.path());

    let (status, ct, body) = fetch(&state, "/robots.txt").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(ct.as_deref(), Some("text/plain; charset=utf-8"));
    assert!(body.contains("Disallow: /api/\n"), "{body}");
    assert!(
        body.contains("Sitemap: http://press.example/sitemap.xml\n"),
        "{body}"
    );

    let (status, _, body) = fetch(&state.with_settings(hidden()), "/robots.txt").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, "User-agent: *\nDisallow: /\n");
}

#[tokio::test]
async fn the_sitemap_is_xml_lists_published_posts_and_has_no_parts_when_small() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, state) = boot_state(tmp.path());
    seed_post(&store, PUBLISHED_SLUG, Status::Published).await;
    seed_post(&store, "unseen-draft", Status::Draft).await;

    let (status, ct, body) = fetch(&state, "/sitemap.xml").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(ct.as_deref(), Some("application/xml; charset=utf-8"));
    let doc = roxmltree::Document::parse(&body).expect("well-formed sitemap");
    let locs: Vec<&str> = doc
        .descendants()
        .filter(|n| n.tag_name().name() == "loc")
        .filter_map(|n| n.text())
        .collect();
    assert_eq!(
        locs,
        [
            "http://press.example/".to_owned(),
            format!("http://press.example/{PUBLISHED_SLUG}")
        ]
    );

    let (status, _, _) = fetch(&state, "/sitemap-1.xml").await;
    assert_eq!(
        status,
        StatusCode::NOT_FOUND,
        "no parts while one file suffices"
    );

    let (status, _, _) = fetch(&state.with_settings(hidden()), "/sitemap.xml").await;
    assert_eq!(
        status,
        StatusCode::NOT_FOUND,
        "a hidden site has no sitemap"
    );
}

/// The `sitemap-{file}` route only answers the exact part shape; any other slug starting
/// `sitemap-` is an ordinary post.
#[tokio::test]
async fn a_post_slug_starting_sitemap_dash_is_still_served() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, state) = boot_state(tmp.path());
    seed_post(&store, "sitemap-tips", Status::Published).await;

    let (status, ct, body) = fetch(&state, "/sitemap-tips").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(ct.unwrap_or_default().starts_with("text/html"));
    assert!(body.contains("<html"), "{body}");
}

/// A wrong method on the `sitemap-{file}` route is the site's HTML 405, like any page.
#[tokio::test]
async fn a_post_to_a_sitemap_dash_path_is_the_html_405() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, state) = boot_state(tmp.path());
    seed_post(&store, "sitemap-tips", Status::Published).await;
    for path in ["/sitemap-tips", "/sitemap-1.xml"] {
        let request = Request::builder()
            .method("POST")
            .uri(path)
            .body(Body::empty())
            .expect("request builds");
        let response = router(state.clone())
            .oneshot(request)
            .await
            .expect("router is infallible");
        assert_eq!(response.status(), StatusCode::METHOD_NOT_ALLOWED, "{path}");
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("body");
        assert!(
            String::from_utf8_lossy(&bytes).contains("<html"),
            "{path}: an HTML page"
        );
    }
}
