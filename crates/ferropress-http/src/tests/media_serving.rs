//! Public media serving (`GET /media/{token}`) through the real router: the bytes and headers
//! a browser gets for a good reference, and the not-found / server-error page for each way a
//! reference can fail to resolve.

use axum::http::HeaderMap;
use ferropress_core::MEDIA_TYPE;
use ferropress_core::ports::BlobKey;

use super::*;

/// Seed a `Media` row with the given `uuid`, `blob_key` and `mime_type` (only the fields the
/// serving path reads, plus `slug`).
async fn seed_media_row(store: &Arc<dyn RhypeStore>, uuid: &str, blob_key: &str, mime: &str) {
    let mut f: HashMap<String, Value> = HashMap::new();
    f.insert("uuid".to_owned(), Value::String(uuid.to_owned()));
    f.insert("slug".to_owned(), Value::String(uuid.to_owned()));
    f.insert("blob_key".to_owned(), Value::String(blob_key.to_owned()));
    f.insert("mime_type".to_owned(), Value::String(mime.to_owned()));
    store
        .create(&TypeName::from(MEDIA_TYPE), f)
        .await
        .expect("seed media row");
}

/// GET `path` → (status, headers, body bytes).
pub(super) async fn fetch(state: &AppState, path: &str) -> (StatusCode, HeaderMap, Vec<u8>) {
    let request = Request::builder()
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
    (status, headers, bytes.to_vec())
}

fn header(headers: &HeaderMap, name: header::HeaderName) -> Option<&str> {
    headers.get(name).and_then(|v| v.to_str().ok())
}

/// Assert `path` answers the theme's not-found page.
async fn assert_not_found_page(state: &AppState, path: &str) {
    let (status, headers, body) = fetch(state, path).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{path}");
    assert!(
        header(&headers, header::CONTENT_TYPE).is_some_and(|ct| ct.starts_with("text/html")),
        "{path}: {headers:?}"
    );
    let body = String::from_utf8(body).expect("utf-8");
    assert!(
        body.contains(ferropress_serve::NOT_FOUND_TITLE),
        "{path}: {body}"
    );
    assert!(
        header(&headers, header::CACHE_CONTROL).is_none_or(|cc| !cc.contains("immutable")),
        "{path}: a miss must never be cached as immutable: {headers:?}"
    );
}

const PNG_BYTES: &[u8] = b"\x89PNG\r\n\x1a\nnot really, but bytes are bytes";

#[tokio::test]
async fn a_media_reference_serves_its_exact_bytes_type_and_an_immutable_cache() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, state) = boot_state(tmp.path());
    seed_media_row(&store, "0a1b-2c3d", "media/0a1b-2c3d.png", "image/png").await;
    state
        .blobs
        .put(
            &BlobKey("media/0a1b-2c3d.png".to_owned()),
            PNG_BYTES.to_vec(),
        )
        .await
        .expect("store blob");

    let (status, headers, body) = fetch(&state, "/media/0a1b-2c3d").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(header(&headers, header::CONTENT_TYPE), Some("image/png"));
    assert_eq!(
        header(&headers, header::CACHE_CONTROL),
        Some("public, max-age=31536000, immutable")
    );
    assert_eq!(body, PNG_BYTES);
}

#[tokio::test]
async fn a_media_row_without_a_type_is_served_as_octet_stream() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, state) = boot_state(tmp.path());
    seed_media_row(&store, "feed-beef", "media/feed-beef.bin", "").await;
    state
        .blobs
        .put(
            &BlobKey("media/feed-beef.bin".to_owned()),
            PNG_BYTES.to_vec(),
        )
        .await
        .expect("store blob");

    let (status, headers, body) = fetch(&state, "/media/feed-beef").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        header(&headers, header::CONTENT_TYPE),
        Some("application/octet-stream"),
        "never an empty Content-Type"
    );
    assert_eq!(body, PNG_BYTES);
}

/// Each way a reference can name nothing servable is the not-found page, not an error and
/// not some other row's bytes.
#[tokio::test]
async fn an_unresolvable_media_reference_is_the_not_found_page() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, state) = boot_state(tmp.path());

    // No row at all.
    assert_not_found_page(&state, "/media/00000000-0000-4000-8000-000000000000").await;

    // A row exists whose uuid is NOT a well-formed token: the charset guard answers 404
    // before any lookup, so even a row stored under it is unreachable.
    seed_media_row(&store, "bad_token", "media/bad_token.png", "image/png").await;
    state
        .blobs
        .put(
            &BlobKey("media/bad_token.png".to_owned()),
            PNG_BYTES.to_vec(),
        )
        .await
        .expect("store blob");
    assert_not_found_page(&state, "/media/bad_token").await;
    // Too long to be a token (65 hex digits).
    assert_not_found_page(&state, &format!("/media/{}", "a".repeat(65))).await;
    // A traversal attempt.
    assert_not_found_page(&state, "/media/..%2Fdb").await;

    // A row with no blob key.
    seed_media_row(&store, "abcd-0001", "", "image/png").await;
    assert_not_found_page(&state, "/media/abcd-0001").await;

    // A row whose bytes are missing from the blob store.
    seed_media_row(&store, "abcd-0002", "media/abcd-0002.png", "image/png").await;
    assert_not_found_page(&state, "/media/abcd-0002").await;
}

/// A blob the store cannot read (here: a directory where its file should be) is a server error
/// page that names nothing internal, never a 404 that would hide the fault.
#[tokio::test]
async fn an_unreadable_blob_is_a_generic_server_error() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, state) = boot_state(tmp.path());
    seed_media_row(&store, "abcd-0003", "media/abcd-0003.png", "image/png").await;
    let blob_path = tmp.path().join("blobs").join("media").join("abcd-0003.png");
    std::fs::create_dir_all(&blob_path).expect("a directory in the blob's place");

    let (status, headers, body) = fetch(&state, "/media/abcd-0003").await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    assert!(
        header(&headers, header::CONTENT_TYPE).is_some_and(|ct| ct.starts_with("text/html")),
        "{headers:?}"
    );
    let body = String::from_utf8(body).expect("utf-8");
    assert!(body.contains("<h1>Something went wrong</h1>"), "{body}");
    assert!(
        !body.contains("abcd-0003") && !body.contains("blobs"),
        "{body}"
    );
}
