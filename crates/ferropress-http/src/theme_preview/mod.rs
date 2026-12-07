//! The **theme preview frame** (`docs/design/theme-editing.md` section 4.3): the routes the
//! admin's preview page frames, and that `preview_theme`'s asset URLs point at.
//!
//! - `GET /_fp/theme-preview/{token}/{*path}` renders the public URL `path` with the draft
//!   or revision the token grants, uncached.
//! - `GET /_fp/theme-preview/{token}/_assets/{version}/{*path}` serves that tree's assets,
//!   which the preview engine's `asset_url` points at, so relative `url()` references
//!   between assets resolve under the same version folder.
//!
//! These are not admin routes: they authenticate by the token in the path, never by the
//! session cookie (see [`service::preview::grant`]). Without a live token they answer 404,
//! so a draft's assets are never public.
//!
//! **Sandboxed.** Every response here carries `Content-Security-Policy: sandbox
//! allow-scripts allow-forms allow-popups` (no `allow-same-origin`), whether or not the
//! frame's own `sandbox` attribute is there: a draft's scripts run, so the preview is
//! faithful, but in an opaque origin, where they cannot read the admin's pages and their
//! requests to `/admin/api` are cross-site, so the `SameSite=Strict` session cookie is not
//! sent. `frame-ancestors 'self'` keeps another site from framing a leaked token. Every
//! response is also `no-store`, `noindex` and `Referrer-Policy: no-referrer`; the assets
//! answer `Access-Control-Allow-Origin: *`, because an opaque origin can only load a module
//! script or a font with CORS (the token still guards them).
//!
//! [`service::preview::grant`]: crate::admin::themes::service::preview::grant

use axum::Router;
use axum::body::Body;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;

use crate::AppState;
use crate::admin::AdminError;
use crate::admin::themes::service::preview::{self, PreviewGrant, Previewed};

mod cache;
mod docs;

pub(crate) use cache::PreviewKey;
pub use cache::ThemePreviews;

/// Where the preview frame is mounted.
pub const THEME_PREVIEW_MOUNT: &str = "/_fp/theme-preview";

/// The `Content-Security-Policy` of every preview response (module docs).
pub const PREVIEW_CSP: &str =
    "sandbox allow-scripts allow-forms allow-popups; frame-ancestors 'self'";

/// The frame routes, mounted with the admin (they need its signing key).
pub(crate) fn routes() -> Router<AppState> {
    Router::new()
        .route(&format!("{THEME_PREVIEW_MOUNT}/{{token}}"), get(page_root))
        .route(&format!("{THEME_PREVIEW_MOUNT}/{{token}}/"), get(page_root))
        .route(
            &format!("{THEME_PREVIEW_MOUNT}/{{token}}/{{*path}}"),
            get(page),
        )
        .route(
            &format!("{THEME_PREVIEW_MOUNT}/{{token}}/_assets/{{version}}/{{*path}}"),
            get(asset),
        )
}

/// `GET /_fp/theme-preview/{token}` (and `…/`): the front page.
async fn page_root(State(state): State<AppState>, Path(token): Path<String>) -> Response {
    render(&state, &token, "/").await
}

/// `GET /_fp/theme-preview/{token}/{*path}`: the public URL `/{path}`.
async fn page(
    State(state): State<AppState>,
    Path((token, path)): Path<(String, String)>,
) -> Response {
    render(&state, &token, &format!("/{path}")).await
}

/// Render `path` with what `token` grants, as the frame shows it.
async fn render(state: &AppState, token: &str, path: &str) -> Response {
    let grant = match granted(state, token).await {
        Ok(grant) => grant,
        Err(response) => return *response,
    };
    let response = match preview::render(state, &grant, path).await {
        Ok(Previewed::Shown(page)) => {
            let status =
                StatusCode::from_u16(page.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
            let html = match page.html {
                Some(html) => html,
                None => docs::failed(path, &page.problems),
            };
            html_response(status, html)
        }
        Ok(Previewed::Gone(why)) => html_response(StatusCode::GONE, docs::gone(&why)),
        Err(error) => server_error(error),
    };
    sandboxed(response)
}

/// `GET /_fp/theme-preview/{token}/_assets/{version}/{*path}`: one asset of what `token`
/// grants (any `version` gets the current file; see [`preview::asset`]).
async fn asset(
    State(state): State<AppState>,
    Path((token, _version, path)): Path<(String, String, String)>,
) -> Response {
    let grant = match granted(&state, &token).await {
        Ok(grant) => grant,
        Err(response) => return cross_origin(*response),
    };
    let response = match preview::asset(&state, &grant, &path).await {
        Ok(Previewed::Shown(Some(asset))) => {
            let mut response = Response::new(Body::from(asset.bytes));
            response.headers_mut().insert(
                header::CONTENT_TYPE,
                HeaderValue::from_str(&asset.content_type).expect("a guessed MIME type is ASCII"),
            );
            response
        }
        Ok(Previewed::Shown(None)) => {
            html_response(StatusCode::NOT_FOUND, docs::no_such_asset(&path))
        }
        Ok(Previewed::Gone(why)) => html_response(StatusCode::GONE, docs::gone(&why)),
        Err(error) => server_error(error),
    };
    cross_origin(sandboxed(response))
}

/// What `token` grants, or the sandboxed 404 for a token that grants nothing (expired,
/// forged, its user gone, logged out or no longer an Administrator).
async fn granted(state: &AppState, token: &str) -> Result<PreviewGrant, Box<Response>> {
    match preview::grant(state, token).await {
        Ok(Some(grant)) => Ok(grant),
        Ok(None) => Err(Box::new(sandboxed(html_response(
            StatusCode::NOT_FOUND,
            docs::not_granted(),
        )))),
        Err(error) => Err(Box::new(sandboxed(server_error(error)))),
    }
}

/// A store fault while previewing: logged, answered without its cause.
fn server_error(error: AdminError) -> Response {
    let (_, _, error) = error.into_parts();
    tracing::error!(error = ?error, "theme preview failed");
    html_response(StatusCode::INTERNAL_SERVER_ERROR, docs::fault())
}

fn html_response(status: StatusCode, html: String) -> Response {
    let mut response = (status, html).into_response();
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/html; charset=utf-8"),
    );
    response
}

/// `response` with the headers every preview response carries (module docs).
fn sandboxed(mut response: Response) -> Response {
    let headers = response.headers_mut();
    set_preview_headers(headers);
    response
}

/// The headers every preview response carries (module docs).
fn set_preview_headers(headers: &mut HeaderMap) {
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(PREVIEW_CSP),
    );
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert(
        "X-Robots-Tag",
        HeaderValue::from_static("noindex, nofollow"),
    );
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
}

/// `response`, readable from any origin (a preview asset; module docs).
fn cross_origin(mut response: Response) -> Response {
    response.headers_mut().insert(
        header::ACCESS_CONTROL_ALLOW_ORIGIN,
        HeaderValue::from_static("*"),
    );
    response
}
