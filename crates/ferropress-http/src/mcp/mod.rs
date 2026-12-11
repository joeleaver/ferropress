//! **MCP** — every Ferropress site serves the [Model Context Protocol] at `/mcp`, so an
//! agent can do what a signed-in person does in the admin, as that person.
//!
//! * **Transport:** Streamable HTTP (rmcp, the official Rust SDK), stateless: each
//!   POST carries one JSON-RPC message and gets its answer as JSON. Nothing is kept
//!   between requests, so any number of server processes can answer.
//! * **Auth:** every request needs `Authorization: Bearer fpat_…`, a per-user API
//!   token ([`crate::admin::api_tokens`]). It acts as its owner, with the owner's role
//!   as stored at that request. A missing or bad token is `401` with
//!   `WWW-Authenticate: Bearer` (RFC 6750) before any MCP message is read. The admin
//!   session cookie is NOT accepted here, so a page in a browser can't drive MCP with
//!   someone's session (no CSRF), and the `Host` allow-list rmcp applies to local
//!   servers is turned off: a DNS-rebinding page has no token to send.
//! * **One code path:** every tool calls the same transport-free service the admin
//!   HTTP API calls (`admin::posts::service`, …) with the same [`AuthedUser`](crate::admin::AuthedUser), so roles,
//!   capabilities, validation and side effects (regeneration, menus, redirects) are
//!   identical. A tool parses, calls, and shapes; it holds no rules of its own.
//! * **Parity:** [`parity`] maps every admin route to its tool, or to the unit that
//!   will add it; a test fails when an admin route has no entry.
//!
//! [Model Context Protocol]: https://modelcontextprotocol.io

use std::sync::Arc;

use axum::Router;
use axum::extract::{Request, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use rmcp::handler::server::router::tool::ToolRouter;
use rmcp::model::{Implementation, ServerCapabilities, ServerConfig};
use rmcp::transport::streamable_http_server::session::local::LocalSessionManager;
use rmcp::transport::streamable_http_server::{StreamableHttpServerConfig, StreamableHttpService};
use rmcp::{ServerHandler, tool_handler};

use crate::AppState;
use crate::admin::{AdminError, api_tokens};
use crate::route_paths::MCP_ENDPOINT;

mod appearance;
mod comments;
mod content;
mod edit;
mod import;
mod media;
mod menus;
mod pages;
pub mod parity;
mod plugins;
mod posts;
mod preview;
mod redirects;
mod reply;
mod site;
mod terms;
#[cfg(test)]
pub(crate) mod tests;
mod themes;
mod users;
mod widgets;

/// The largest MCP request body accepted: the largest of the big payloads, plus room for
/// the envelope. Media arrives base64-encoded inside the JSON-RPC message (the upload
/// limit's encoded size, 4/3), a theme draft write may be as large as the admin route
/// takes ([`MAX_DRAFT_WRITE_BYTES`](crate::admin::themes::routes::MAX_DRAFT_WRITE_BYTES)),
/// and a theme archive arrives base64-encoded too (the import route's limit,
/// [`MAX_IMPORT_ARCHIVE_BYTES`](crate::admin::themes::routes::MAX_IMPORT_ARCHIVE_BYTES),
/// at 4/3), as may a WordPress export sent as `content_base64`
/// ([`MAX_EXPORT_BYTES`](crate::import::jobs::MAX_EXPORT_BYTES), at 4/3), so whatever a
/// person can upload or write in the admin, an agent can send here. A caller who may
/// import gets [`MAX_IMPORT_REQUEST_BYTES`] instead.
const MAX_REQUEST_BYTES: usize = {
    let media = crate::admin::media::MAX_UPLOAD_BYTES.div_ceil(3) * 4;
    let draft = crate::admin::themes::routes::MAX_DRAFT_WRITE_BYTES;
    let archive = crate::admin::themes::routes::MAX_IMPORT_ARCHIVE_BYTES.div_ceil(3) * 4;
    let export = crate::import::jobs::MAX_EXPORT_BYTES.div_ceil(3) * 4;
    let mut largest = media;
    if export > largest {
        largest = export;
    }
    if draft > largest {
        largest = draft;
    }
    if archive > largest {
        largest = archive;
    }
    largest + 64 * 1024
};

/// The largest request body accepted from a caller who may import a WordPress export.
/// An export sent as `content` is a JSON string, and JSON may escape any byte of it as
/// `\u00XX`, six bytes for one (a quote or a backslash takes two, a control character
/// or any non-ASCII character up to six, as the sender's encoder chooses). So an
/// export within [`MAX_EXPORT_BYTES`](crate::import::jobs::MAX_EXPORT_BYTES) can take
/// up to six times that on the wire: the size the import refuses is the export's own,
/// checked once it is decoded, never its escaped length here.
const MAX_IMPORT_REQUEST_BYTES: usize = 6 * crate::import::jobs::MAX_EXPORT_BYTES + 64 * 1024;

/// What the server tells a client about itself when it connects.
const INSTRUCTIONS: &str = "\
This is a Ferropress site. You act as the user whose API token you hold, with that \
user's role: an action they couldn't take in the admin fails here the same way.

Content (posts and pages) is read and written as Markdown, in the admin editor's own \
dialect, or as Ferropress's block-tree JSON when Markdown can't say something exactly. \
Every read returns both, and says when the Markdown left something out \
(markdown_omits). Embeds and plugin blocks appear in the Markdown as fenced JSON \
(```fp:embed holding {\"provider\",\"url\"}, ```fp:custom holding \
{\"plugin\",\"name\",\"data\"}); keep them, or write new ones the same way. Markdown a post can't hold is \
refused with where it is, never dropped. Images in content are Media: upload with \
upload_media, then reference the returned url.

Posts and pages move between statuses: draft, pending (submitted for review), \
published, scheduled (published with a future date), private. delete_post and \
delete_page move one to the trash (it leaves the site and is kept); restore_post and \
restore_page bring it back as a draft, and only an item already in the trash can be \
deleted for good (delete_post_permanently, delete_page_permanently). \
Publishing needs publish rights over the item; dates are wall-clock times in the \
site's time zone (YYYY-MM-DDTHH:MM:SS).

Navigation menus are separate from pages: publishing a page doesn't put it in the \
site's header. To link a page there, call add_menu_item with the theme location \
(list_menu_locations names them; \"primary\" is usually the header) and the page's id.

An Administrator can edit a theme's code (its templates, stylesheets and scripts): \
write_theme_files changes a draft, validate_theme runs the checks, publish_theme makes \
it live as a new revision, and revert_theme goes back. Every change is kept in the \
theme's history (list_theme_revisions, diff_theme), and export_theme_changes gives the \
changes as a patch to commit to the theme's own repository (or as a zip, the whole theme \
if you ask). import_theme adds a new theme from a zip of its folder.";

/// The instructions the server sends: [`INSTRUCTIONS`], then what MCP can't do yet,
/// generated from the parity table's `NotYet` rows (see [`parity::not_yet_sentence`]).
fn instructions(table: &[parity::Entry]) -> String {
    match parity::not_yet_sentence(table) {
        Some(not_yet) => format!("{INSTRUCTIONS}\n\n{not_yet}"),
        None => INSTRUCTIONS.to_owned(),
    }
}

/// The `/mcp` route, behind bearer-token auth. Mounted by [`crate::router`] when the
/// admin is enabled (tokens are an admin feature).
pub(crate) fn routes(state: &AppState) -> Router<AppState> {
    let server_state = state.clone();
    let service = StreamableHttpService::new(
        move || Ok(FerropressMcp::new(server_state.clone())),
        Arc::new(LocalSessionManager::default()),
        StreamableHttpServerConfig::default()
            // Stateless, JSON answers: no session to keep, no stream to hold open.
            .with_legacy_session_mode(false)
            .with_json_response(true)
            // Bearer auth is mandatory (above): the Host check guards cookie-less
            // local servers against DNS rebinding, which a token already defeats.
            .disable_allowed_hosts()
            // The limit per caller is [`require_token`]'s, which reads the body first.
            .with_max_request_body_bytes(MAX_IMPORT_REQUEST_BYTES),
    );
    Router::new()
        .route_service(MCP_ENDPOINT, service)
        .layer(middleware::from_fn_with_state(state.clone(), require_token))
}

/// Authenticate the bearer token and put its [`AuthedUser`](crate::admin::AuthedUser) in the request's
/// extensions, where the tools read it. Refuses with 401 (or 500 on a store fault)
/// before the request reaches MCP. Then reads the body under the caller's limit
/// ([`request_limit`]), refusing a larger one with 413.
async fn require_token(State(state): State<AppState>, req: Request, next: Next) -> Response {
    let Some(secret) = bearer(req.headers()) else {
        return unauthorized(None);
    };
    match api_tokens::service::authenticate(&state, secret).await {
        Ok(caller) => {
            let limit = request_limit(&caller);
            let (mut parts, body) = req.into_parts();
            let body = match read_body(&parts.headers, body, limit).await {
                Ok(body) => body,
                Err((status, error)) => {
                    return (status, axum::Json(serde_json::json!({ "error": error })))
                        .into_response();
                }
            };
            parts.extensions.insert(caller);
            next.run(Request::from_parts(parts, body)).await
        }
        Err(AdminError::Unauthorized) => unauthorized(Some("invalid_token")),
        Err(other) => other.into_response(),
    }
}

/// The largest body `caller` may send: [`MAX_IMPORT_REQUEST_BYTES`] for one who may
/// import a WordPress export, [`MAX_REQUEST_BYTES`] for everyone else.
fn request_limit(caller: &crate::admin::AuthedUser) -> usize {
    if crate::import::Importer::authorize(caller).is_ok() {
        MAX_IMPORT_REQUEST_BYTES
    } else {
        MAX_REQUEST_BYTES
    }
}

/// The body, read whole when it is at most `limit` bytes; otherwise the 413 (or the
/// 400 of a body that could not be read), with its words. A declared length over the
/// limit is refused before anything is read.
async fn read_body(
    headers: &HeaderMap,
    body: axum::body::Body,
    limit: usize,
) -> Result<axum::body::Body, (StatusCode, String)> {
    use http_body_util::{BodyExt, LengthLimitError, Limited};

    let declared = headers
        .get(header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse::<u64>().ok());
    if declared.is_some_and(|n| n > limit as u64) {
        return Err(too_large(limit));
    }
    match Limited::new(body, limit).collect().await {
        Ok(collected) => Ok(axum::body::Body::from(collected.to_bytes())),
        Err(e) if e.downcast_ref::<LengthLimitError>().is_some() => Err(too_large(limit)),
        Err(e) => Err((
            StatusCode::BAD_REQUEST,
            format!("the request body could not be read: {e}"),
        )),
    }
}

/// 413: the request is larger than this caller may send.
fn too_large(limit: usize) -> (StatusCode, String) {
    (
        StatusCode::PAYLOAD_TOO_LARGE,
        format!(
            "the request is larger than {} MiB, the most this token's user may send",
            limit >> 20
        ),
    )
}

/// The token in an `Authorization: Bearer <token>` header (the scheme is
/// case-insensitive, RFC 9110 §11.1).
fn bearer(headers: &HeaderMap) -> Option<&str> {
    let value = headers.get(header::AUTHORIZATION)?.to_str().ok()?;
    let (scheme, token) = value.split_once(' ')?;
    scheme
        .eq_ignore_ascii_case("bearer")
        .then(|| token.trim())
        .filter(|t| !t.is_empty())
}

/// 401 with the RFC 6750 challenge: no `error` when no token was sent (§3.1), and
/// `invalid_token` when one was and it didn't authenticate.
fn unauthorized(error: Option<&str>) -> Response {
    let challenge = match error {
        None => r#"Bearer realm="ferropress""#.to_owned(),
        Some(code) => format!(r#"Bearer realm="ferropress", error="{code}""#),
    };
    let mut resp = (
        StatusCode::UNAUTHORIZED,
        axum::Json(serde_json::json!({
            "error": "an API token is required: Authorization: Bearer fpat_… (create one in the admin under Profile → Your API tokens, or with `ferropress-server create-token`)"
        })),
    )
        .into_response();
    if let Ok(value) = HeaderValue::from_str(&challenge) {
        resp.headers_mut().insert(header::WWW_AUTHENTICATE, value);
    }
    resp
}

/// The MCP server: the site's state and the tools, which are split by area
/// ([`posts`], [`pages`], [`media`], [`menus`], [`site`], [`terms`], [`comments`],
/// [`redirects`], [`import`], [`users`], [`appearance`], [`plugins`], [`preview`], [`widgets`],
/// [`themes`]) and
/// combined here.
#[derive(Clone)]
pub(crate) struct FerropressMcp {
    state: AppState,
    tool_router: ToolRouter<Self>,
}

impl FerropressMcp {
    fn new(state: AppState) -> Self {
        Self {
            state,
            tool_router: Self::posts_router()
                + Self::pages_router()
                + Self::media_router()
                + Self::menus_router()
                + Self::site_router()
                + Self::terms_router()
                + Self::comments_router()
                + Self::redirects_router()
                + Self::import_router()
                + Self::users_router()
                + Self::appearance_router()
                + Self::plugins_router()
                + Self::preview_router()
                + Self::widgets_router()
                + Self::themes_router()
                + Self::theme_history_router()
                + Self::theme_lineage_router()
                + Self::theme_delete_router()
                + Self::theme_archive_router(),
        }
    }
}

#[tool_handler(router = self.tool_router)]
impl ServerHandler for FerropressMcp {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(
                Implementation::new("ferropress", env!("CARGO_PKG_VERSION"))
                    .with_title(self.state.settings.current().title.clone()),
            )
            .with_instructions(instructions(parity::ADMIN_PARITY))
    }
}

/// The tool names [`FerropressMcp`] serves (the parity test checks the table against
/// this, so a table entry can't name a tool that doesn't exist).
#[cfg(test)]
pub(crate) fn tool_names(state: AppState) -> Vec<String> {
    FerropressMcp::new(state)
        .tool_router
        .list_all()
        .into_iter()
        .map(|t| t.name.into_owned())
        .collect()
}
