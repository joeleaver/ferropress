//! The analytics setting on a live site: set in the settings API, core adds the GA4 snippet to
//! the head of every public page (cached ones included, at the next request) and of the
//! not-found page, never to the admin's draft preview; a bad id is refused on its field, and
//! choosing no provider takes the snippet off every page again.

use super::live_site::{LiveSite, boot_live};
use super::*;

const LOADER: &str = "https://www.googletagmanager.com/gtag/js?id=G-ABC123XYZ9";

/// A published post, created through the admin API; returns its id.
async fn create_post(site: &LiveSite, cookie: &str, slug: &str) -> u64 {
    let tree = BlockTree::from_blocks(vec![Block {
        uid: "01J00000000000000000000GA4".to_owned(),
        kind: BlockKind::Paragraph {
            runs: vec![InlineRun {
                text: "Measured words.".to_owned(),
                marks: Vec::new(),
                href: None,
                new_window: false,
                color: None,
            }],
            align: None,
            font_size: None,
        },
        children: Vec::new(),
        style: None,
    }])
    .to_json_value()
    .expect("block tree serializes");
    let (code, body) = site
        .admin(
            "POST",
            "/admin/api/posts",
            cookie,
            serde_json::json!({
                "title": "Measured", "slug": slug, "status": "published", "block_tree": tree,
            }),
        )
        .await;
    assert_eq!(code, StatusCode::OK, "create post: {body}");
    body["id"].as_u64().expect("post id")
}

/// PUT the analytics settings.
async fn set_analytics(
    site: &LiveSite,
    cookie: &str,
    provider: &str,
    id: &str,
) -> (StatusCode, serde_json::Value) {
    site.admin(
        "PUT",
        "/admin/api/settings",
        cookie,
        serde_json::json!({ "values": {
            "analytics.provider": provider,
            "analytics.id": id,
        }}),
    )
    .await
}

/// An authenticated GET of an admin HTML page → (status, body).
async fn admin_page(site: &LiveSite, cookie: &str, uri: &str) -> (StatusCode, String) {
    let request = Request::builder()
        .uri(uri)
        .header(header::COOKIE, cookie)
        .body(Body::empty())
        .expect("request builds");
    let response = router(site.state.clone())
        .oneshot(request)
        .await
        .expect("router is infallible");
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("response body collects");
    (status, String::from_utf8(bytes.to_vec()).expect("utf-8"))
}

/// Whether `body` carries the snippet for G-ABC123XYZ9 inside its head.
fn head_has_snippet(body: &str) -> bool {
    let head_end = body.find("</head>").expect("the page has a head");
    let head = &body[..head_end];
    head.contains(LOADER) && head.contains("data-measurement-id=\"G-ABC123XYZ9\"")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_snippet_follows_the_setting_on_every_public_page_and_never_the_admin() {
    let dir = tempfile::tempdir().unwrap();
    let site = boot_live(dir.path()).await;
    let cookie = site.admin_session("root").await;
    let post = create_post(&site, &cookie, "measured").await;

    // Off by default; and the post's page is cached before the setting changes.
    let body = site
        .visit_until("/measured", "the post", |s, b| {
            s == StatusCode::OK && b.contains("Measured words.")
        })
        .await;
    assert!(
        !body.contains("googletagmanager"),
        "no analytics by default"
    );

    // A bad id is refused on its field, and nothing is saved.
    for bad in ["UA-1234-5", "G-abc\"><script>alert(1)</script>", ""] {
        let (code, answer) = set_analytics(&site, &cookie, "ga4", bad).await;
        assert_eq!(code, StatusCode::BAD_REQUEST, "{bad:?}: {answer}");
        assert_eq!(answer["field"], "analytics.id", "{answer}");
    }
    let (_, _, body) = site.visit("/measured").await;
    assert!(!body.contains("googletagmanager"));

    // A valid id (lower case, as pasted) is saved canonical, and shows on the cached page,
    // the front page and the not-found page.
    let (code, saved) = set_analytics(&site, &cookie, "ga4", " g-abc123xyz9 ").await;
    assert_eq!(code, StatusCode::OK, "{saved}");
    assert_eq!(saved["values"]["analytics.id"], "G-ABC123XYZ9");
    site.visit_until("/measured", "the snippet on the cached post", |s, b| {
        s == StatusCode::OK && head_has_snippet(b)
    })
    .await;
    let (_, _, front) = site.visit("/").await;
    assert!(head_has_snippet(&front), "{front}");
    let (status, _, missing) = site.visit("/no-such-page").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert!(head_has_snippet(&missing), "{missing}");
    assert_eq!(missing.matches(LOADER).count(), 1, "added once");

    // The admin's draft preview of the same post renders the public theme, without it.
    let (status, preview) = admin_page(&site, &cookie, &format!("/admin/preview/{post}")).await;
    assert_eq!(status, StatusCode::OK, "{preview}");
    assert!(preview.contains("Measured words."), "{preview}");
    assert!(!preview.contains("googletagmanager"), "{preview}");

    // No provider: the snippet leaves the pages it was on, cached or not.
    let (code, saved) = set_analytics(&site, &cookie, "none", "G-ABC123XYZ9").await;
    assert_eq!(code, StatusCode::OK, "{saved}");
    site.visit_until("/measured", "the snippet gone", |s, b| {
        s == StatusCode::OK && !b.contains("googletagmanager")
    })
    .await;
    let (_, _, missing) = site.visit("/no-such-page").await;
    assert!(!missing.contains("googletagmanager"));
}
