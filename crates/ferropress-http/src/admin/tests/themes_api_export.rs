//! The theme export download (`GET /admin/api/themes/{id}/export?format=patch`; the zip form
//! is in `themes_api_zip`,
//! `docs/design/theme-editing-surface.md` section 8.1): the patch as an attachment that never
//! renders, and the refusals of a format or state it doesn't offer.

use serde_json::json;

use super::themes_api::{Site, THEME};
use super::*;

/// GET `uri` as the Administrator: status, the headers asked for, and the body as text.
async fn download(site: &Site, uri: &str) -> (StatusCode, axum::http::HeaderMap, String) {
    let resp = router(site.state.clone())
        .oneshot(
            Request::get(uri)
                .header(header::COOKIE, &site.cookie)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let status = resp.status();
    let headers = resp.headers().clone();
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    (status, headers, String::from_utf8(bytes.to_vec()).unwrap())
}

#[tokio::test]
async fn the_live_edits_download_as_a_patch_that_never_renders() {
    let dir = tempfile::tempdir().unwrap();
    let site = Site::boot(dir.path()).await;
    let t = format!("/admin/api/themes/{THEME}");
    let edited = site.base_with_title("<title>exported</title>").await;
    let v = site.write_base(0, &edited).await;
    let (status, body) = site.publish(v, "to export").await;
    assert_eq!(status, StatusCode::OK, "{body}");

    // `format` defaults to patch, and `from` to live.
    for uri in [format!("{t}/export?format=patch"), format!("{t}/export")] {
        let (status, headers, patch) = download(&site, &uri).await;
        assert_eq!(status, StatusCode::OK, "{uri}: {patch}");
        assert_eq!(headers[header::CONTENT_TYPE], "text/x-diff; charset=utf-8");
        assert_eq!(
            headers[header::CONTENT_DISPOSITION],
            "attachment; filename=\"minimal-live-r2.patch\""
        );
        assert_eq!(headers[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
        assert_eq!(headers[header::CACHE_CONTROL], "no-store");
        assert!(patch.starts_with("Ferropress theme export\n"), "{patch}");
        assert!(patch.contains("from: live revision 2\n"), "{patch}");
        assert!(
            patch.contains("diff --git a/base.html b/base.html\n"),
            "{patch}"
        );
        assert!(patch.contains("+<title>exported</title>\n"), "{patch}");
    }

    // A revision and the draft download too, each named for what it is.
    let (status, headers, patch) = download(&site, &format!("{t}/export?from=1")).await;
    assert_eq!(status, StatusCode::OK, "{patch}");
    assert_eq!(
        headers[header::CONTENT_DISPOSITION],
        "attachment; filename=\"minimal-r1.patch\""
    );
    assert!(
        patch.contains("no changes: the tree equals its base"),
        "{patch}"
    );
    site.write_base(0, &edited.replace("exported", "drafted"))
        .await;
    let (status, headers, patch) = download(&site, &format!("{t}/export?from=draft")).await;
    assert_eq!(status, StatusCode::OK, "{patch}");
    assert_eq!(
        headers[header::CONTENT_DISPOSITION],
        "attachment; filename=\"minimal-draft.patch\""
    );
    assert!(patch.contains("+<title>drafted</title>\n"), "{patch}");
}

#[tokio::test]
async fn an_unoffered_format_or_state_is_refused_with_its_field() {
    let dir = tempfile::tempdir().unwrap();
    let site = Site::boot(dir.path()).await;
    let t = format!("/admin/api/themes/{THEME}");
    for (query, field) in [
        ("format=tar", "format"),
        ("format=patch&scope=theme", "scope"),
        ("scope=changes", "scope"),
        ("format=zip&scope=everything", "scope"),
        ("format=zip&from=base", "from"),
        ("from=base", "from"),
        ("from=head", "from"),
        ("from=other@1", "from"),
    ] {
        let (status, body) = site.call("GET", &format!("{t}/export?{query}"), None).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{query}: {body}");
        assert_eq!(body["field"], json!(field), "{query}: {body}");
    }
    // No draft, no revision 9, no such theme: 404s with a message.
    for uri in [
        format!("{t}/export?from=draft"),
        format!("{t}/export?from=9"),
        "/admin/api/themes/nope/export".to_owned(),
    ] {
        let (status, body) = site.call("GET", &uri, None).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{uri}: {body}");
        assert!(
            body["error"].as_str().is_some_and(|m| !m.is_empty()),
            "{body}"
        );
    }
}
