//! The size of a WordPress export sent over MCP is the export's own, not its escaped
//! size in the request: a caller who may import has room for any JSON encoding of the
//! largest export, and anyone else the ordinary limit.

use axum::body::Bytes;

use super::*;
use crate::admin::tests::import_apply::site;

/// A `tools/call` of import_wordpress whose `content` is `bytes` control characters: each
/// is one byte of the export and six in the request (`\u0001`, as every JSON encoder
/// writes it).
fn escaped_export_call(bytes: usize) -> Bytes {
    let content = "\u{1}".repeat(bytes);
    let body = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "tools/call",
        "params": { "name": "import_wordpress", "arguments": { "content": content } },
    });
    Bytes::from(body.to_string())
}

/// POST `body` to `/mcp` with `token`, declaring its length or streaming it without.
async fn post(state: &AppState, token: &str, body: Bytes, declared: bool) -> (StatusCode, Value) {
    let mut builder = Request::builder()
        .method("POST")
        .uri("/mcp")
        .header(header::HOST, "blog.example.test")
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::ACCEPT, "application/json, text/event-stream")
        .header(header::AUTHORIZATION, format!("Bearer {token}"));
    let body = if declared {
        builder = builder.header(header::CONTENT_LENGTH, body.len());
        Body::from(body)
    } else {
        let chunks: Vec<Result<Bytes, std::io::Error>> = body
            .chunks(1 << 20)
            .map(|c| Ok(Bytes::copy_from_slice(c)))
            .collect();
        Body::from_stream(tokio_stream::iter(chunks))
    };
    let resp = router(state.clone())
        .oneshot(builder.body(body).unwrap())
        .await
        .unwrap();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    let value = serde_json::from_slice(&bytes)
        .unwrap_or_else(|_| json!({ "raw": String::from_utf8_lossy(&bytes).into_owned() }));
    (status, value)
}

#[tokio::test]
async fn an_export_is_measured_as_itself_not_as_its_escaped_request() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state, _) = site(dir.path()).await;
    let admin = token_for(&store, "root", "administrator").await;
    let editor = token_for(&store, "ed", "editor").await;

    // An "export" within the 64 MiB an export may be, that escapes to more than any
    // other request may be.
    let size = super::super::MAX_REQUEST_BYTES / 6 + (1 << 20);
    let body = escaped_export_call(size);
    assert!(body.len() > super::super::MAX_REQUEST_BYTES);
    assert!(size < crate::import::jobs::MAX_EXPORT_BYTES);

    // An Administrator's reaches the tool, which reads it for what it is: no export.
    {
        let (status, answer) = post(&state, &admin, body.clone(), true).await;
        assert_eq!(status, StatusCode::OK, "{answer}");
        let result = &answer["result"];
        assert_eq!(result["isError"], true, "{answer}");
        assert_eq!(
            result["structuredContent"]["error"], "invalid_input",
            "{answer}"
        );
    }

    // Anyone else's is over their limit, refused before it is read (declared) or as
    // soon as it passes the limit (streamed).
    for declared in [true, false] {
        let (status, answer) = post(&state, &editor, body.clone(), declared).await;
        assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE, "{answer}");
        assert!(
            answer["error"].as_str().unwrap().contains("MiB"),
            "{answer}"
        );
    }
}

/// A `tools/call` of `tool` whose argument `field` is `bytes` letters, with the
/// tool's name before its arguments (`name_first`, as most clients write it) or
/// after them.
fn call_of(tool: &str, field: &str, bytes: usize, name_first: bool) -> Bytes {
    let arguments = json!({ field: "A".repeat(bytes) }).to_string();
    let params = if name_first {
        format!(r#"{{"name":"{tool}","arguments":{arguments}}}"#)
    } else {
        format!(r#"{{"arguments":{arguments},"name":"{tool}"}}"#)
    };
    Bytes::from(format!(
        r#"{{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{params}}}"#
    ))
}

#[tokio::test]
async fn only_an_import_call_may_be_larger_than_any_other_request() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state, _) = site(dir.path()).await;
    let admin = token_for(&store, "root", "administrator").await;
    let over = super::super::MAX_REQUEST_BYTES + (1 << 20);

    // Another tool's request over the ordinary limit is refused for an Administrator
    // too, whether its name comes first or last, its length declared or not.
    for name_first in [true, false] {
        let body = call_of("upload_media", "data_base64", over, name_first);
        for declared in [true, false] {
            let (status, answer) = post(&state, &admin, body.clone(), declared).await;
            assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE, "{answer}");
            let error = answer["error"].as_str().unwrap();
            assert!(error.contains("import_wordpress"), "{error}");
        }
    }

    // The import's own reaches the tool, its name before or after the export.
    for name_first in [true, false] {
        let body = call_of("import_wordpress", "content_base64", over, name_first);
        let (status, answer) = post(&state, &admin, body, false).await;
        assert_eq!(status, StatusCode::OK, "{answer}");
        assert_eq!(answer["result"]["isError"], true, "{answer}");
        assert_eq!(
            answer["result"]["structuredContent"]["error"], "invalid_input",
            "{answer}"
        );
    }
}

/// The tool the larger limit is for is one MCP serves, by that name.
#[tokio::test]
async fn the_larger_limit_names_the_import_tool() {
    let dir = tempfile::tempdir().unwrap();
    let (_, state, _) = site(dir.path()).await;
    assert!(
        crate::mcp::tool_names(state)
            .iter()
            .any(|t| t == super::super::body::IMPORT_TOOL)
    );
}
