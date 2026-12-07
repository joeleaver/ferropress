//! Binary theme assets through the admin routes (`docs/design/theme-editing.md` section 4.5,
//! `docs/design/theme-editing-surface.md` sections 6.1 and 7): an image and a font uploaded
//! into the draft as base64, read back as base64, published, and served by the site; the
//! refusals of an oversized asset, a disallowed type and a mislabelled one; how the diff and
//! the export patch show them.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde_json::json;

use super::themes_api::{Site, THEME};
use super::*;
use ferropress_serve::themes::live::LiveThemes;
use ferropress_serve::themes::stored::StoredThemes;

/// A small PNG: its signature, then bytes that are not UTF-8.
const PNG: &[u8] =
    b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x01\0\0\0\x01\x08\x06\0\0\0\x1f\x15\xc4\x89";

/// A WOFF2 font header and some table bytes.
fn font() -> Vec<u8> {
    b"wOF2\0\x01\0\0"
        .iter()
        .copied()
        .chain((0..=255u8).cycle().take(2048))
        .collect()
}

/// GET `uri` with no session (as a visitor): status, headers and the body's bytes.
async fn visit(site: &Site, uri: &str) -> (StatusCode, axum::http::HeaderMap, Vec<u8>) {
    let resp = router(site.state.clone())
        .oneshot(Request::get(uri).body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = resp.status();
    let headers = resp.headers().clone();
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    (status, headers, bytes.to_vec())
}

/// Serve the theme's live revision, as the regen loop does after a publish.
async fn serve_live(site: &Site) {
    let stored = StoredThemes::new(site.state.store.clone(), site.state.blobs.clone());
    LiveThemes::new(stored, site.state.theme.clone())
        .refresh(THEME)
        .await
        .expect("serve the live revision");
}

#[tokio::test]
async fn an_uploaded_image_and_font_are_published_and_served() {
    let dir = tempfile::tempdir().unwrap();
    let site = Site::boot(dir.path()).await;
    let t = format!("/admin/api/themes/{THEME}");
    let font = font();
    let (status, written) = site
        .call(
            "PUT",
            &format!("{t}/draft"),
            Some(json!({"draft_version": 0, "files": [
                {"path": "assets/img/logo.png", "content_base64": STANDARD.encode(PNG)},
                {"path": "assets/fonts/body.woff2", "content_base64": STANDARD.encode(&font)},
            ]})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{written}");
    assert_eq!(written["quick_check"]["errors"], json!([]), "{written}");

    // Each reads back as base64, byte for byte, with its size and hash.
    for (path, bytes) in [
        ("assets/img/logo.png", PNG),
        ("assets/fonts/body.woff2", &font[..]),
    ] {
        let (status, file) = site
            .call("GET", &format!("{t}/files/{path}?from=draft"), None)
            .await;
        assert_eq!(status, StatusCode::OK, "{file}");
        assert_eq!(file["encoding"], "base64", "{path}");
        assert_eq!(
            STANDARD.decode(file["content"].as_str().unwrap()).unwrap(),
            bytes
        );
        assert_eq!(file["size"], bytes.len());
    }

    // The diff against live shows each as its old and new size.
    let (_, diff) = site
        .call("GET", &format!("{t}/diff?from=live&to=draft"), None)
        .await;
    let logo = diff["files"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["path"] == "assets/img/logo.png")
        .expect("the logo is in the diff");
    assert_eq!(logo["status"], "added");
    assert!(logo["patch"].is_null(), "{logo}");
    assert_eq!(logo["binary"]["old_size"], json!(null));
    assert_eq!(logo["binary"]["new_size"], PNG.len());

    let (status, published) = site.publish(1, "Add a logo and a font").await;
    assert_eq!(status, StatusCode::OK, "{published}");
    assert_eq!(
        published["changes"]["added"],
        json!(["assets/fonts/body.woff2", "assets/img/logo.png"])
    );

    // The site serves both, as their own types, cacheable for good.
    serve_live(&site).await;
    for (rel, bytes, mime) in [
        ("img/logo.png", PNG, "image/png"),
        ("fonts/body.woff2", &font[..], "font/woff2"),
    ] {
        let (version, _) = site.state.theme.asset(THEME, rel).expect("served");
        let (status, headers, body) =
            visit(&site, &format!("/_fp/theme/{THEME}/{version}/{rel}")).await;
        assert_eq!(status, StatusCode::OK, "{rel}");
        assert_eq!(headers[header::CONTENT_TYPE], mime, "{rel}");
        assert_eq!(headers[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
        assert!(
            headers[header::CACHE_CONTROL]
                .to_str()
                .unwrap()
                .contains("immutable")
        );
        assert_eq!(body, bytes, "{rel} byte for byte");
    }
}

#[tokio::test]
async fn an_oversized_a_disallowed_and_a_mislabelled_asset_are_refused() {
    let dir = tempfile::tempdir().unwrap();
    let site = Site::boot(dir.path()).await;
    let t = format!("/admin/api/themes/{THEME}");
    let mut huge = PNG.to_vec();
    huge.resize(16 * 1024 * 1024 + 1, 0);
    let cases = [
        ("assets/img/huge.png", huge, "asset-size"),
        ("assets/img/photo.bmp", b"BM\0\0".to_vec(), "asset-type"),
        ("assets/page.html", b"<script>".to_vec(), "asset-type"),
        (
            "assets/img/fake.png",
            b"<svg onload=x>".to_vec(),
            "asset-content",
        ),
    ];
    for (path, bytes, check) in cases {
        let (status, body) = site
            .call(
                "PUT",
                &format!("{t}/draft"),
                Some(json!({"draft_version": 0, "files": [
                    {"path": path, "content_base64": STANDARD.encode(&bytes)},
                ]})),
            )
            .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{path}: {body}");
        let problems = body["problems"].as_array().expect("problems");
        assert!(
            problems
                .iter()
                .any(|p| p["check"] == check && p["path"] == path),
            "{path}: {body}"
        );
    }
    // Nothing was written: there is still no draft.
    let (_, themes) = site.call("GET", "/admin/api/themes", None).await;
    assert!(themes["themes"][1]["draft"].is_null(), "{themes}");
}

#[tokio::test]
async fn the_export_patch_carries_an_image_as_a_git_binary_patch() {
    let dir = tempfile::tempdir().unwrap();
    let site = Site::boot(dir.path()).await;
    let t = format!("/admin/api/themes/{THEME}");
    let (status, written) = site
        .call(
            "PUT",
            &format!("{t}/draft"),
            Some(json!({"draft_version": 0, "files": [
                {"path": "assets/img/logo.png", "content_base64": STANDARD.encode(PNG)},
            ]})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{written}");
    let (status, body) = site.publish(1, "Add a logo").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, _, patch) = visit_as_admin(&site, &format!("{t}/export")).await;
    assert_eq!(status, StatusCode::OK);
    let patch = String::from_utf8(patch).expect("a patch is ASCII");
    assert!(
        patch.contains(
            "diff --git a/assets/img/logo.png b/assets/img/logo.png\nnew file mode 100644\n"
        ) && patch.contains("GIT binary patch\nliteral 33\n"),
        "{patch}"
    );
}

/// GET `uri` with the Administrator's session.
async fn visit_as_admin(site: &Site, uri: &str) -> (StatusCode, axum::http::HeaderMap, Vec<u8>) {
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
    (status, headers, bytes.to_vec())
}
