//! Error responses for requests no handler answers: an unknown path (404) or a known path hit
//! with the wrong method (405).
//!
//! The answer's FORMAT follows the namespace, not the status. The machine APIs — the island
//! API under `/api/` and the admin API under `/admin/api/` — always answer with the same
//! `{"error": "…"}` JSON body their handlers use, so a client never has to parse an HTML page.
//! Every other path is something a person opens in a browser: a 404 renders the active theme's
//! not-found page (see [`ferropress_serve::render_not_found`]), and a 405 or 500 gets core's
//! minimal HTML status document ([`ferropress_serve::status_page`]). Nothing answers in bare
//! plain text.

use axum::Json;
use axum::extract::{Request, State};
use axum::http::{HeaderValue, Method, StatusCode, header};
use axum::response::{Html, IntoResponse, Response};
use serde::Serialize;

use crate::AppState;

/// The `{"error": …}` body shared with the island and admin API error types.
#[derive(Serialize)]
struct ErrorBody {
    error: &'static str,
}

/// Whether `path` is in a machine-API namespace (`/api/…`, `/admin/api[/…]` or
/// `/mcp[/…]`), whose errors
/// must stay JSON. The bare `/api` is deliberately NOT included: it is not an API endpoint and
/// stays an ordinary public path.
pub(crate) fn is_api_path(path: &str) -> bool {
    path.starts_with("/api/")
        || path == "/admin/api"
        || path.starts_with("/admin/api/")
        || path == crate::route_paths::MCP_ENDPOINT
        || path
            .strip_prefix(crate::route_paths::MCP_ENDPOINT)
            .is_some_and(|rest| rest.starts_with('/'))
}

/// The JSON 404 for an unknown path under an API namespace.
pub(crate) fn api_not_found() -> Response {
    (
        StatusCode::NOT_FOUND,
        Json(ErrorBody { error: "not found" }),
    )
        .into_response()
}

/// The themed public 404 for `path`, with status 404.
pub(crate) async fn page_not_found(state: &AppState, path: &str) -> Response {
    let html = state
        .theme
        .serving()
        .render_not_found(&state.chrome().chrome(), path)
        .await;
    (StatusCode::NOT_FOUND, Html(html)).into_response()
}

/// The public 500: core's status document, never the theme (the theme may be what failed).
/// The real cause is logged by the caller and never reaches the body.
pub(crate) fn page_server_error(state: &AppState) -> Response {
    let html = ferropress_serve::status_page(
        state.settings.current().title_or_default(),
        "Something went wrong",
        "The server couldn't build this page. Please try again in a moment.",
    );
    (StatusCode::INTERNAL_SERVER_ERROR, Html(html)).into_response()
}

/// The 405 for a public page path: pages answer only `GET` and `HEAD`.
pub(crate) fn page_method_not_allowed(state: &AppState, path: &str) -> Response {
    let mut response = method_not_allowed_body(state, path);
    response
        .headers_mut()
        .insert(header::ALLOW, HeaderValue::from_static("GET, HEAD"));
    response
}

/// Whether the page fallback answers `method` (a read: `GET`, or `HEAD` which axum serves from
/// the `GET` response).
pub(crate) fn is_page_method(method: &Method) -> bool {
    method == Method::GET || method == Method::HEAD
}

/// The router-wide 405 fallback for a ROUTED path hit with a method it does not serve. axum
/// still sets the `Allow` header listing the methods the route does serve; this handler only
/// supplies the body, in the namespace's format.
pub(crate) async fn method_not_allowed(State(state): State<AppState>, req: Request) -> Response {
    let path = req.uri().path();
    let response = method_not_allowed_body(&state, path);
    if path.starts_with(ferropress_core::forms::FORM_ENDPOINT_PREFIX) {
        // Nothing a form's address answers is ever kept, this included.
        return crate::forms::no_store(response);
    }
    response
}

fn method_not_allowed_body(state: &AppState, path: &str) -> Response {
    if is_api_path(path) {
        return (
            StatusCode::METHOD_NOT_ALLOWED,
            Json(ErrorBody {
                error: "method not allowed",
            }),
        )
            .into_response();
    }
    let html = ferropress_serve::status_page(
        state.settings.current().title_or_default(),
        "Method not allowed",
        "This address can't be used that way.",
    );
    (StatusCode::METHOD_NOT_ALLOWED, Html(html)).into_response()
}
