//! Site files end to end on a live site: a file uploaded over MCP or the admin API is
//! served at its own path, as uploaded, through the real feed follower that keeps the
//! site-file table current beside the regen loop; a replacement serves the new bytes, a
//! delete frees the path; and the limits hold. Which paths a file may take, and which
//! writes a file's path refuses, are in `site_file_claims`.

use axum::http::HeaderMap;
use serde_json::json;

use super::live_site::{LiveSite, boot_live};
use super::media_serving::fetch;
use super::redirect_admin::until_answers;
use super::*;
use crate::mcp::tests::{call, ok, refused, token_for};

use ferropress_core::site_files::MAX_FILE_BYTES;

const TOOL_HTML: &str = "<!doctype html><title>Tool</title><p>A standalone tool.</p>";

fn header(headers: &HeaderMap, name: header::HeaderName) -> Option<&str> {
    headers.get(name).and_then(|v| v.to_str().ok())
}

/// A `multipart/form-data` body: a `file` part, then a text part for each `(name, value)`.
pub(super) fn multipart(
    filename: &str,
    bytes: &[u8],
    fields: &[(&str, &str)],
) -> (String, Vec<u8>) {
    let boundary = "FerropressSiteFileBoundary51c2";
    let mut body = Vec::new();
    body.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
    body.extend_from_slice(
        format!("Content-Disposition: form-data; name=\"file\"; filename=\"{filename}\"\r\n")
            .as_bytes(),
    );
    body.extend_from_slice(b"Content-Type: application/octet-stream\r\n\r\n");
    body.extend_from_slice(bytes);
    body.extend_from_slice(b"\r\n");
    for (name, value) in fields {
        body.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
        body.extend_from_slice(
            format!("Content-Disposition: form-data; name=\"{name}\"\r\n\r\n").as_bytes(),
        );
        body.extend_from_slice(value.as_bytes());
        body.extend_from_slice(b"\r\n");
    }
    body.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
    (format!("multipart/form-data; boundary={boundary}"), body)
}

/// POST a multipart upload to the admin API as `cookie`; the status and the JSON answer.
pub(super) async fn admin_upload(
    site: &LiveSite,
    cookie: &str,
    filename: &str,
    bytes: &[u8],
    fields: &[(&str, &str)],
) -> (StatusCode, serde_json::Value) {
    let (content_type, body) = multipart(filename, bytes, fields);
    let request = Request::builder()
        .method("POST")
        .uri("/admin/api/site-files")
        .header(header::COOKIE, cookie)
        .header(header::CONTENT_TYPE, content_type)
        .body(Body::from(body))
        .expect("request builds");
    let response = router(site.state.clone())
        .oneshot(request)
        .await
        .expect("router is infallible");
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("response body collects");
    let json = serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null);
    (status, json)
}

/// Wait until `path` serves `body` (the follower applies a write a moment after it lands).
pub(super) async fn until_served(site: &LiveSite, path: &str, body: &[u8]) -> HeaderMap {
    let mut last = None;
    for _ in 0..4000 {
        let (status, headers, got) = fetch(&site.state, path).await;
        if status == StatusCode::OK && got == body {
            return headers;
        }
        last = Some((status, String::from_utf8_lossy(&got).into_owned()));
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
    panic!("GET {path}: never served the upload, last answer {last:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_file_uploaded_over_mcp_is_served_at_its_path_as_uploaded() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let site = boot_live(tmp.path()).await;
    let token = token_for(&site.store, "root", "administrator").await;

    let (status, _, _) = fetch(&site.state, "/tool.html").await;
    assert_eq!(status, StatusCode::NOT_FOUND, "nothing there before");

    let answer = ok(
        &site.state,
        &token,
        "upload_site_file",
        json!({ "path": "tool.html", "text": TOOL_HTML }),
    )
    .await;
    assert_eq!(answer["created"], true);
    assert_eq!(
        answer["file"]["path"], "/tool.html",
        "the path is made absolute"
    );
    assert_eq!(answer["file"]["content_type"], "text/html; charset=utf-8");
    assert_eq!(answer["file"]["byte_size"], TOOL_HTML.len());

    let headers = until_served(&site, "/tool.html", TOOL_HTML.as_bytes()).await;
    assert_eq!(
        header(&headers, header::CONTENT_TYPE),
        Some("text/html; charset=utf-8")
    );
    assert_eq!(
        header(&headers, header::CACHE_CONTROL),
        Some("public, no-cache")
    );
    assert_eq!(
        header(&headers, header::X_CONTENT_TYPE_OPTIONS),
        Some("nosniff")
    );
    let sha = answer["file"]["sha256"].as_str().unwrap();
    let etag = header(&headers, header::ETAG).expect("an ETag").to_owned();
    assert!(etag.contains(sha), "the ETag is the content hash: {etag}");
    // The page chrome isn't added: the bytes are exactly what was uploaded.
    assert!(header(&headers, header::CONTENT_SECURITY_POLICY).is_none());

    // A revalidation with the ETag is a 304 with no body.
    let request = Request::builder()
        .uri("/tool.html")
        .header(header::IF_NONE_MATCH, &etag)
        .body(Body::empty())
        .unwrap();
    let response = router(site.state.clone()).oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::NOT_MODIFIED);
    assert_eq!(response.headers().get(header::ETAG).unwrap(), etag.as_str());

    // HEAD answers the headers and the length, without the body.
    let request = Request::builder()
        .method("HEAD")
        .uri("/tool.html")
        .body(Body::empty())
        .unwrap();
    let response = router(site.state.clone()).oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response.headers().get(header::CONTENT_LENGTH).unwrap(),
        TOOL_HTML.len().to_string().as_str()
    );
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    assert!(body.is_empty());

    // A binary file, given as base64, under a nested path.
    let png = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAAC0lEQVR42mNk+P+/HgAFhAJ/wlseKgAAAABJRU5ErkJggg==";
    let png_bytes = {
        use base64::Engine as _;
        base64::engine::general_purpose::STANDARD
            .decode(png)
            .unwrap()
    };
    ok(
        &site.state,
        &token,
        "upload_site_file",
        json!({ "path": "/tools/icon.png", "data_base64": png }),
    )
    .await;
    let headers = until_served(&site, "/tools/icon.png", &png_bytes).await;
    assert_eq!(header(&headers, header::CONTENT_TYPE), Some("image/png"));

    let listed = ok(&site.state, &token, "list_site_files", json!({})).await;
    let paths: Vec<&str> = listed["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["path"].as_str().unwrap())
        .collect();
    assert_eq!(paths, ["/tool.html", "/tools/icon.png"], "listed by path");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_admin_upload_is_replaced_only_on_request_and_a_delete_frees_the_path() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let site = boot_live(tmp.path()).await;
    let cookie = site.admin_session("owner").await;

    // No path: the file's own name at the site root.
    let (status, row) = admin_upload(&site, &cookie, "tool.html", TOOL_HTML.as_bytes(), &[]).await;
    assert_eq!(status, StatusCode::CREATED, "{row}");
    assert_eq!(row["path"], "/tool.html");
    until_served(&site, "/tool.html", TOOL_HTML.as_bytes()).await;
    let first_blob_count = std::fs::read_dir(tmp.path().join("blobs/site-files"))
        .map(|d| d.count())
        .unwrap_or_default();
    assert_eq!(first_blob_count, 1);

    // The same path again, without `replace`: refused, and the old file still serves.
    let (status, answer) = admin_upload(&site, &cookie, "tool.html", b"<p>new</p>", &[]).await;
    assert_eq!(status, StatusCode::CONFLICT, "{answer}");
    assert_eq!(answer["field"], "path", "{answer}");

    // With `replace`: the new bytes serve under the same id, and the old blob is gone.
    let (status, replaced) = admin_upload(
        &site,
        &cookie,
        "whatever.html",
        b"<p>new</p>",
        &[("path", "/tool.html"), ("replace", "true")],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{replaced}");
    assert_eq!(replaced["id"], row["id"]);
    assert_eq!(replaced["created_at"], row["created_at"]);
    until_served(&site, "/tool.html", b"<p>new</p>").await;
    let blobs = std::fs::read_dir(tmp.path().join("blobs/site-files"))
        .unwrap()
        .count();
    assert_eq!(blobs, 1, "the replaced file's blob was discarded");

    // Delete: the path answers 404 and is free for a post.
    let id = row["id"].as_u64().unwrap();
    let (status, _) = site
        .admin(
            "DELETE",
            &format!("/admin/api/site-files/{id}"),
            &cookie,
            json!(null),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    until_answers(&site, "/tool.html", (StatusCode::NOT_FOUND, None)).await;
    let blobs = std::fs::read_dir(tmp.path().join("blobs/site-files"))
        .unwrap()
        .count();
    assert_eq!(blobs, 0, "the deleted file's blob was discarded");
    let (status, listed) = site
        .admin("GET", "/admin/api/site-files", &cookie, json!(null))
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(listed, json!({ "files": [] }));
    // The freed path takes a post.
    let token = token_for(&site.store, "root", "administrator").await;
    ok(
        &site.state,
        &token,
        "create_post",
        json!({ "title": "Tool", "slug": "tool.html", "status": "published", "markdown": "Hi." }),
    )
    .await;

    // Deleting it again is a 404.
    let (status, _) = site
        .admin(
            "DELETE",
            &format!("/admin/api/site-files/{id}"),
            &cookie,
            json!(null),
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_limits_hold_and_only_administrators_manage_files() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let site = boot_live(tmp.path()).await;
    let token = token_for(&site.store, "root", "administrator").await;
    let cookie = site.admin_session("owner").await;

    let refusal = |args: serde_json::Value| {
        let state = site.state.clone();
        let token = token.clone();
        async move {
            let (is_error, answer) = call(&state, &token, "upload_site_file", args).await;
            assert!(is_error, "should be refused: {answer}");
            (
                answer["error"].as_str().unwrap_or_default().to_owned(),
                answer["field"].as_str().unwrap_or_default().to_owned(),
            )
        }
    };
    // A type outside the allowed set, and paths that aren't a plain file path.
    for path in [
        "/tool.php",
        "/tool",
        "/a/../tool.html",
        "/.env.txt",
        "/tool%20x.html",
        "//tool.html",
    ] {
        let (kind, field) = refusal(json!({ "path": path, "text": "x" })).await;
        assert_eq!(
            (kind.as_str(), field.as_str()),
            ("invalid_input", "path"),
            "{path}"
        );
    }
    // `/.well-known/` is the one dot folder a file may live under.
    ok(
        &site.state,
        &token,
        "upload_site_file",
        json!({ "path": "/.well-known/security.txt", "text": "Contact: mailto:x@example.test" }),
    )
    .await;
    // A text type must be UTF-8.
    let not_utf8 = {
        use base64::Engine as _;
        base64::engine::general_purpose::STANDARD.encode([0xff, 0xfe, 0x00])
    };
    let (kind, field) = refusal(json!({ "path": "/a.css", "data_base64": not_utf8 })).await;
    assert_eq!((kind.as_str(), field.as_str()), ("invalid_input", "file"));

    // One byte over the size limit is refused, at the limit is accepted.
    let at_limit = vec![b'a'; MAX_FILE_BYTES];
    let (status, answer) = admin_upload(&site, &cookie, "big.txt", &at_limit, &[]).await;
    assert_eq!(status, StatusCode::CREATED, "{answer}");
    let over = vec![b'a'; MAX_FILE_BYTES + 1];
    let (status, answer) = admin_upload(&site, &cookie, "bigger.txt", &over, &[]).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{answer}");
    assert_eq!(answer["field"], "file", "{answer}");

    // Editors and Authors can't list, upload or delete.
    for role in ["editor", "author"] {
        let other = token_for(&site.store, &format!("an-{role}"), role).await;
        for (tool, args) in [
            ("list_site_files", json!({})),
            ("upload_site_file", json!({ "path": "/x.txt", "text": "x" })),
            ("delete_site_file", json!({ "id": 1 })),
        ] {
            assert_eq!(
                refused(&site.state, &other, tool, args).await,
                "forbidden",
                "{role} {tool}"
            );
        }
        let cookie = site.session_as(&format!("web-{role}"), role).await;
        let (status, _) = admin_upload(&site, &cookie, "x.txt", b"x", &[]).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{role}");
    }
    let listed = ok(&site.state, &token, "list_site_files", json!({})).await;
    assert_eq!(
        listed["files"].as_array().unwrap().len(),
        2,
        "nothing refused was stored"
    );
}

/// A `method` request for `path`, with `If-None-Match: etag` when given.
async fn send(
    state: &AppState,
    method: &str,
    path: &str,
    etag: Option<&str>,
) -> (StatusCode, HeaderMap, Vec<u8>) {
    let mut request = Request::builder().method(method).uri(path);
    if let Some(etag) = etag {
        request = request.header(header::IF_NONE_MATCH, etag);
    }
    let response = router(state.clone())
        .oneshot(request.body(Body::empty()).expect("request builds"))
        .await
        .expect("router is infallible");
    let status = response.status();
    let headers = response.headers().clone();
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("response body collects");
    (status, headers, bytes.to_vec())
}

#[tokio::test]
async fn a_live_table_that_trails_a_replace_serves_the_new_file_not_a_404() {
    // No feed follower runs here: the live table keeps whatever it was last given, as it
    // does on any instance between a replace and its reload.
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, state) = crate::mcp::tests::boot(tmp.path());
    let token = token_for(&store, "root", "administrator").await;
    let upload = |text: &str, replace: bool| json!({ "path": "/tool.html", "text": text, "replace": replace });
    ok(
        &state,
        &token,
        "upload_site_file",
        upload("<p>one</p>", false),
    )
    .await;
    state.site_files.set(
        ferropress_serve::load_site_files(&store)
            .await
            .expect("load site files"),
    );
    let (status, headers, body) = send(&state, "GET", "/tool.html", None).await;
    assert_eq!(
        (status, body.as_slice()),
        (StatusCode::OK, &b"<p>one</p>"[..])
    );
    let old_etag = header(&headers, header::ETAG).expect("an ETag").to_owned();

    // Replaced: the old bytes are gone, the table still names them.
    ok(
        &state,
        &token,
        "upload_site_file",
        upload("<p>two!</p>", true),
    )
    .await;
    let stale = state
        .site_files
        .lookup("/tool.html")
        .expect("still in the table");
    assert_eq!(
        stale.etag(),
        old_etag,
        "the table still names the old bytes"
    );
    let (status, headers, body) = send(&state, "GET", "/tool.html", None).await;
    assert_eq!(
        (status, body.as_slice()),
        (StatusCode::OK, &b"<p>two!</p>"[..])
    );
    let new_etag = header(&headers, header::ETAG).expect("an ETag").to_owned();
    assert_ne!(new_etag, old_etag, "the new file's ETag");
    // A cache holding the old file is sent the new one, not told its copy is current.
    let (status, _, body) = send(&state, "GET", "/tool.html", Some(&old_etag)).await;
    assert_eq!(
        (status, body.as_slice()),
        (StatusCode::OK, &b"<p>two!</p>"[..])
    );
    let (status, _, _) = send(&state, "GET", "/tool.html", Some(&new_etag)).await;
    assert_eq!(status, StatusCode::NOT_MODIFIED);
    // A HEAD gives the new file's length.
    let (status, headers, body) = send(&state, "HEAD", "/tool.html", None).await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.is_empty());
    assert_eq!(header(&headers, header::CONTENT_LENGTH), Some("11"));
    assert_eq!(header(&headers, header::ETAG), Some(new_etag.as_str()));

    // Deleted: the table still names it, and the path answers "not found".
    let id = ok(&state, &token, "list_site_files", json!({})).await["files"][0]["id"].clone();
    ok(&state, &token, "delete_site_file", json!({ "id": id })).await;
    let (status, _, _) = send(&state, "GET", "/tool.html", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _, _) = send(&state, "HEAD", "/tool.html", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}
