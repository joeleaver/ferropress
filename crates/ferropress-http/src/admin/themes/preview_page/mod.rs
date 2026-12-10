//! `GET /admin/theme-preview/{id}?path=&rev=`: the **theme preview page**
//! (`docs/design/theme-editing.md` section 4.3, `docs/design/theme-editing-surface.md`
//! section 7.1).
//!
//! An ordinary admin page (the session cookie, `ManageThemes`) that mints a preview token for
//! theme `id`'s draft, or for revision `rev` (`live` names the live one), and frames the
//! sandboxed preview of the public URL `path` (default `/`). A bar above the frame says what
//! is previewed, holds the address box (another path is another GET of this page, so a
//! fresh token), and says that search and comments are not live in preview. Links inside
//! the previewed page lead to the public site.
//!
//! The page is HTML for a person in a browser tab, so its refusals are HTML pages too, with
//! the admin's statuses: 401 asks them to sign in, 403 says only Administrators preview
//! themes, 400 and 404 say what was wrong with the address. The frame carries the
//! `sandbox` attribute as well as the frame routes' own CSP sandbox (either alone confines
//! the draft's scripts to an opaque origin). The page itself is `no-store`, `noindex`,
//! `Referrer-Policy: no-referrer` (the token is in the frame's URL) and cannot be framed.

use axum::extract::{Path, Query, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{Html, IntoResponse, Response};
use ferropress_auth::preview_token::PreviewTarget;
use ferropress_serve::content::escape_html;
use serde::Deserialize;

use super::service::StateRef;
use super::service::preview::{frame_url, mint, page_path, target_of};
use crate::AppState;
use crate::admin::{AdminError, AuthedUser};

mod style;

/// The frame's `sandbox` attribute: scripts, forms and popups, never `allow-same-origin`
/// (the same grant as the frame routes' CSP).
pub const FRAME_SANDBOX: &str = "allow-scripts allow-forms allow-popups";

/// The page's query.
#[derive(Debug, Default, Deserialize)]
pub struct PreviewQuery {
    /// The public URL to preview (default `/`).
    pub path: Option<String>,
    /// A revision number, or `live`; absent previews the draft.
    pub rev: Option<String>,
}

/// `GET /admin/theme-preview/{id}?path=&rev=` (module docs).
pub async fn page(
    State(state): State<AppState>,
    who: Result<AuthedUser, AdminError>,
    Path(id): Path<String>,
    Query(query): Query<PreviewQuery>,
) -> Response {
    match build(&state, who, &id, &query).await {
        Ok(html) => respond(StatusCode::OK, html),
        Err(error) => refusal(&id, error),
    }
}

/// What the page shows of `id`, as minted for the caller.
struct Shown {
    theme_id: String,
    theme_name: String,
    target: PreviewTarget,
    path: String,
    /// `None` for an empty `rev` (the draft); else the raw value, kept for the address box.
    rev: Option<String>,
    frame: String,
}

async fn build(
    state: &AppState,
    who: Result<AuthedUser, AdminError>,
    id: &str,
    query: &PreviewQuery,
) -> Result<String, AdminError> {
    let who = who?;
    who.theme_editor()?;
    let path = page_path(query.path.as_deref().unwrap_or("/"))?;
    let rev = query
        .rev
        .as_deref()
        .map(str::trim)
        .filter(|r| !r.is_empty());
    let target = match rev {
        None => PreviewTarget::Draft,
        Some(raw) => target_of(state, id, StateRef::parse(raw, "rev")?).await?,
    };
    let token = mint(state, &who, id, target).await?;
    let theme_name = state
        .theme
        .choices()
        .into_iter()
        .find(|c| c.value == id)
        .map_or_else(|| id.to_owned(), |c| c.label);
    Ok(render(&Shown {
        theme_id: id.to_owned(),
        theme_name,
        target,
        frame: frame_url(&token, &path),
        path,
        rev: rev.map(str::to_owned),
    }))
}

/// The page for `shown`.
fn render(shown: &Shown) -> String {
    let id = escape_html(&shown.theme_id);
    let name = escape_html(&shown.theme_name);
    let (state_html, back_hash, back_label, title_state) = match shown.target {
        PreviewTarget::Draft => (
            "draft".to_owned(),
            "edit",
            "Back to the editor",
            "draft".to_owned(),
        ),
        PreviewTarget::Revision(n) => (
            format!("revision <b>{n}</b>"),
            "history",
            "Back to history",
            format!("revision {n}"),
        ),
    };
    let rev_field = match &shown.rev {
        Some(rev) => format!(
            r#"<input type="hidden" name="rev" value="{}">"#,
            escape_html(rev)
        ),
        None => String::new(),
    };
    let path_value = escape_html(shown.path.trim_start_matches('/'));
    let frame = escape_html(&shown.frame);
    let shown_path = escape_html(&shown.path);
    format!(
        r#"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<meta name="robots" content="noindex, nofollow">
<title>Preview · {name} · {title_state}</title>
<style>{css}</style>
</head>
<body>
<header class="pv-bar">
  <div class="pv-what">
    <span class="stamp">Preview</span>
    <span class="pv-theme">{name}</span>
    <span class="pv-state">{state_html}</span>
  </div>
  <form class="pv-addr" method="get" action="/admin/theme-preview/{id}" role="search" aria-label="Preview another page">
    <label><span class="pv-origin" aria-hidden="true">/</span>
      <input name="path" value="{path_value}" placeholder="front page" aria-label="Path on this site" autocomplete="off" spellcheck="false">
    </label>
    {rev_field}
    <button class="btn btn--primary" type="submit">Show</button>
  </form>
  <p class="pv-note">Search and comments are not live in preview, and links lead to the public site. The preview lasts 15 minutes; reload this page for a fresh one.</p>
  <a class="btn btn--ghost" href="/admin#themes/{id}/{back_hash}">{back_label}</a>
</header>
<main class="pv-proof">
  <iframe title="Preview of {shown_path} with {name}, {title_state}" src="{frame}" sandbox="{sandbox}" referrerpolicy="no-referrer"></iframe>
</main>
</body>
</html>
"#,
        css = style::CSS,
        sandbox = FRAME_SANDBOX,
    )
}

/// The page for a refused request: the status, and what to do about it.
fn refusal(id: &str, error: AdminError) -> Response {
    let (field, _, error) = error.into_parts();
    let (status, heading, body) = match error {
        AdminError::Unauthorized => (
            StatusCode::UNAUTHORIZED,
            "Sign in to preview",
            r#"Your admin session has ended. <a href="/admin">Sign in</a>, then open the preview again."#.to_owned(),
        ),
        AdminError::Forbidden | AdminError::ForbiddenBecause(_) => (
            StatusCode::FORBIDDEN,
            "You aren't allowed to preview themes",
            "Theme editing and its preview are for Administrators.".to_owned(),
        ),
        AdminError::BadRequest(message) => (
            StatusCode::BAD_REQUEST,
            match field.as_deref() {
                Some("path") => "That is not a page address",
                _ => "That is not a revision",
            },
            escape_html(&message),
        ),
        AdminError::NotFound => (
            StatusCode::NOT_FOUND,
            "Nothing to preview",
            format!("There is no theme {} to preview.", escape_html(id)),
        ),
        AdminError::NotFoundBecause(message) => (
            StatusCode::NOT_FOUND,
            "Nothing to preview",
            escape_html(&message),
        ),
        other => {
            tracing::error!(error = ?other, theme = %id, "the theme preview page failed");
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                "The preview failed",
                "Something went wrong on the server. Reload to try again.".to_owned(),
            )
        }
    };
    let html = format!(
        r#"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<meta name="robots" content="noindex, nofollow">
<title>{heading}</title>
<style>{css}</style>
</head>
<body>
<main class="pv-msg"><h1>{heading}</h1><p>{body}</p></main>
</body>
</html>
"#,
        css = style::CSS,
    );
    respond(status, html)
}

/// `html` with the page's headers (module docs).
fn respond(status: StatusCode, html: String) -> Response {
    let mut response = (status, Html(html)).into_response();
    let headers = response.headers_mut();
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
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static("frame-ancestors 'none'"),
    );
    response
}
