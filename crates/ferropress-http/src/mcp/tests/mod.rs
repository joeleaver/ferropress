//! MCP through the real HTTP transport: each test drives `POST /mcp` on the full
//! router with a bearer token, as a remote client would.

use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use serde_json::{Value, json};
use tower::ServiceExt;

use ferropress_auth::api_token;
use ferropress_core::api_tokens;
use ferropress_core::store::RhypeStore;
use ferropress_core::value::now_millis;

pub(crate) use crate::admin::tests::{boot, seed_taxonomy, seed_user};
use crate::{AppState, router};

mod appearance;
/// WordPress import over MCP: jobs, uploads by id, refusals.
mod block_styles;
mod blocks;
mod buttons;
mod colors;
mod comments;
mod content;
mod font_sizes;
mod import;
/// Import control over MCP: the busy answer, cancel_import_job.
mod import_control;
/// An export's size over MCP is its own, not its escaped size in the request.
mod import_limit;
mod layouts;
mod links;
mod media_and_settings;
mod menus;
mod more;
mod page_templates;
mod plugins;
mod posts;
mod preview;
mod redirects;
mod terms;
mod text_align;
mod themes;
/// Images and fonts over MCP: base64 both ways, refusals, export.
mod themes_assets;
/// Deleting and restoring a store-owned theme over MCP.
mod themes_delete;
/// Forks, lineage and cross-theme diffs over MCP.
mod themes_lineage;
/// The admin's rules over MCP: the built-in's files read-only, conflict markers refused.
mod themes_polish;
mod themes_preview;
mod themes_redeploy;
mod themes_refusals;
/// What this instance serves for each theme: `list_themes`' `this_server` over MCP.
mod themes_this_server;
/// Themes as zip archives over MCP: import_theme, and the zip form of the export.
mod themes_zip;
mod transport;
mod trash;
mod updates;
mod users;
mod widgets;

/// Seed a user with `role` and mint them a token; return the secret.
pub(crate) async fn token_for(store: &Arc<dyn RhypeStore>, slug: &str, role: &str) -> String {
    let user = seed_user(store, slug, "hunter2hunter2", role).await;
    token_of(store, user).await
}

/// Issue an API token for the existing user `user`; returns its secret.
pub(crate) async fn token_of(
    store: &Arc<dyn RhypeStore>,
    user: ferropress_core::value::ObjectId,
) -> String {
    let minted = api_token::mint();
    api_tokens::issue(
        store.as_ref(),
        user,
        "test",
        &minted.digest,
        &minted.hint,
        now_millis(),
    )
    .await
    .expect("issue token");
    minted.secret
}

/// POST one JSON-RPC request to `/mcp`; return the HTTP status and the JSON body.
pub(crate) async fn rpc(
    state: &AppState,
    token: Option<&str>,
    method: &str,
    params: Value,
) -> (StatusCode, Value) {
    let mut builder = Request::builder()
        .method("POST")
        .uri("/mcp")
        // Every HTTP/1.1 client sends Host (rmcp requires it); any host is accepted.
        .header(header::HOST, "blog.example.test")
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::ACCEPT, "application/json, text/event-stream");
    if let Some(token) = token {
        builder = builder.header(header::AUTHORIZATION, format!("Bearer {token}"));
    }
    let body = json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params });
    let resp = router(state.clone())
        .oneshot(builder.body(Body::from(body.to_string())).unwrap())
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

/// Call a tool; return `(is_error, structured content)`. Panics on a transport or
/// protocol failure, which no tool test expects.
pub(crate) async fn call(state: &AppState, token: &str, tool: &str, args: Value) -> (bool, Value) {
    let (status, body) = rpc(
        state,
        Some(token),
        "tools/call",
        json!({ "name": tool, "arguments": args }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{tool}: {body}");
    let result = body
        .get("result")
        .unwrap_or_else(|| panic!("{tool}: no result in {body}"));
    let is_error = result["isError"].as_bool().unwrap_or(false);
    (is_error, result["structuredContent"].clone())
}

/// Call a tool that must succeed; return its answer.
pub(crate) async fn ok(state: &AppState, token: &str, tool: &str, args: Value) -> Value {
    let (is_error, answer) = call(state, token, tool, args).await;
    assert!(!is_error, "{tool} failed: {answer}");
    answer
}

/// Call a tool that must be refused; return the error kind (`forbidden`, …).
pub(crate) async fn refused(state: &AppState, token: &str, tool: &str, args: Value) -> String {
    let (is_error, answer) = call(state, token, tool, args).await;
    assert!(is_error, "{tool} should have been refused: {answer}");
    answer["error"].as_str().unwrap_or_default().to_owned()
}

/// GET a public path: status and body text.
pub(crate) async fn public_get(state: &AppState, path: &str) -> (StatusCode, String) {
    let resp = router(state.clone())
        .oneshot(Request::get(path).body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    (status, String::from_utf8_lossy(&bytes).into_owned())
}

/// GET an admin path with a session cookie (as a person in the admin would): status
/// and body text.
pub(crate) async fn admin_get(state: &AppState, path: &str, cookie: &str) -> (StatusCode, String) {
    let resp = router(state.clone())
        .oneshot(
            Request::get(path)
                .header(header::COOKIE, cookie)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
        .await
        .unwrap();
    (status, String::from_utf8_lossy(&bytes).into_owned())
}
