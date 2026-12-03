//! Upload size limits: a real photo larger than axum's 2 MiB default body limit is
//! accepted (the media route's own limit), and a file over the handler's cap gets
//! the admin API's JSON error.

use super::media::{multipart_image, tiny_png};
use super::*;

use crate::admin::media::MAX_UPLOAD_BYTES;

/// A valid PNG padded to `len` bytes. `imagesize` reads only the header, and
/// decoders stop at `IEND`, so the trailing bytes stand in for a large photo's
/// pixel data.
fn png_of_len(len: usize) -> Vec<u8> {
    let mut png = tiny_png();
    png.resize(len, 0);
    png
}

/// POST a multipart upload of `bytes`; returns (status, body json).
async fn upload(state: &AppState, cookie: &str, bytes: &[u8]) -> (StatusCode, serde_json::Value) {
    let (ct, body) = multipart_image("photo.png", "image/png", bytes, "a photo");
    let req = Request::builder()
        .method("POST")
        .uri("/admin/api/media")
        .header(header::COOKIE, cookie)
        .header(header::CONTENT_TYPE, ct)
        .body(Body::from(body))
        .unwrap();
    let resp = router(state.clone()).oneshot(req).await.unwrap();
    let status = resp.status();
    (status, to_json(resp).await)
}

#[tokio::test]
async fn an_upload_over_axums_default_limit_is_accepted_and_served_intact() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    let cookie = admin_cookie(&state, &store).await;

    let photo = png_of_len(3 * 1024 * 1024);
    let (status, body) = upload(&state, &cookie, &photo).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["mime_type"], "image/png");
    let url = body["url"].as_str().expect("a url").to_owned();

    let req = Request::builder().uri(&url).body(Body::empty()).unwrap();
    let resp = router(state).oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let served = axum::body::to_bytes(resp.into_body(), 4 * 1024 * 1024)
        .await
        .unwrap();
    assert!(served == photo, "the served bytes are the uploaded bytes");
}

#[tokio::test]
async fn an_upload_over_the_cap_gets_the_json_error() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    let cookie = admin_cookie(&state, &store).await;

    let (status, body) = upload(&state, &cookie, &png_of_len(MAX_UPLOAD_BYTES + 1)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(
        body,
        serde_json::json!({
            "error": format!(
                "image is too large ({} bytes; max {MAX_UPLOAD_BYTES})",
                MAX_UPLOAD_BYTES + 1
            )
        })
    );
    assert!(
        store
            .scan(&TypeName::from(MEDIA_TYPE))
            .await
            .unwrap()
            .is_empty(),
        "a refused upload stores nothing"
    );
}

#[tokio::test]
async fn a_body_over_the_routes_limit_is_refused_as_too_large() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    let cookie = admin_cookie(&state, &store).await;

    // The route allows the per-file cap plus 1 MiB of multipart framing; a body past
    // that is cut off by the limit while it streams, so a huge upload is never held
    // in memory. The user is told the file is too large, not that it is malformed.
    let (status, body) = upload(&state, &cookie, &png_of_len(MAX_UPLOAD_BYTES + (1 << 20))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(
        body,
        serde_json::json!({
            "error": format!("image is too large (max {MAX_UPLOAD_BYTES} bytes)")
        })
    );
    assert!(
        store
            .scan(&TypeName::from(MEDIA_TYPE))
            .await
            .unwrap()
            .is_empty(),
        "a refused upload stores nothing"
    );
}

#[tokio::test]
async fn an_oversized_file_part_is_refused_even_when_a_small_one_follows() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, state) = boot(tmp.path());
    let cookie = admin_cookie(&state, &store).await;

    // Two `file` parts: the first over the cap, the second a valid tiny PNG. The whole
    // body still fits under the route's body limit.
    let (ct, mut body) = multipart_image(
        "big.png",
        "image/png",
        &png_of_len(MAX_UPLOAD_BYTES + 1),
        "",
    );
    let (_, small) = multipart_image("small.png", "image/png", &tiny_png(), "");
    let close = b"--FerropressTestBoundary8f3a--\r\n";
    body.truncate(body.len() - close.len());
    body.extend_from_slice(&small);
    let req = Request::builder()
        .method("POST")
        .uri("/admin/api/media")
        .header(header::COOKIE, &cookie)
        .header(header::CONTENT_TYPE, ct)
        .body(Body::from(body))
        .unwrap();
    let resp = router(state.clone()).oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
    assert!(
        store
            .scan(&TypeName::from(MEDIA_TYPE))
            .await
            .unwrap()
            .is_empty(),
        "the small part must not be stored in place of the refused one"
    );
}
