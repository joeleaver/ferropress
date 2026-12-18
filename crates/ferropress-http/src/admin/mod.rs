//! The **admin API** + SPA shell — the authenticated, rhypedb-backed surface the
//! rinch admin app (login → post list → editor) calls.
//!
//! Mirrors the [`island`](crate::island) module's ownership + error conventions
//! (invariant #6: HTTP is owned in-process; handlers reach data only through the
//! injected [`RhypeStore`](ferropress_core::store::RhypeStore) on
//! [`AppState`](crate::AppState)). It differs in one way: every endpoint except
//! `login`/`logout` requires a valid **session** — an HMAC-signed token
//! ([`ferropress_auth`]) carried in an HttpOnly cookie. The [`AuthedUser`]
//! extractor verifies that cookie, reads the user once (revocation and the
//! current role; see `session`) and yields the caller; handlers then gate on a
//! [`Capability`].
//!
//! The API speaks Ferropress's OWN `BlockTree` JSON. The `BlockTree ⇄ rinch DocNode`
//! conversion the editor needs lives client-side in the wasm SPA. (This crate uses
//! the same conversion, `ferropress-editor-bridge`, only for MCP's Markdown.)

use std::borrow::Cow;
use std::sync::Arc;

use axum::Json;
use axum::extract::Request;
use axum::extract::rejection::JsonRejection;
use axum::http::StatusCode;
use axum::response::{Html, IntoResponse, Response};
use serde::Serialize;

use ferropress_auth::SigningKey;
use ferropress_core::actor::{Actor, Credential};
use ferropress_core::error::CoreError;
use ferropress_core::query::Edge;
use ferropress_core::role::{Capability, Role};
use ferropress_core::store::RhypeStore;
use ferropress_core::theme_editor::ThemeEditor;
use ferropress_core::value::{FieldMap, ObjectId};
use ferropress_serve::themes::gate::Issue;

pub mod api_tokens;
pub mod auth;
pub(crate) mod authorship;
pub mod block_styles;
pub mod colors;
pub mod comments;
mod content_ops;
pub mod font_sizes;
pub mod import;
pub mod media;
mod media_holders;
mod media_usage;
pub mod menus;
pub mod pages;
pub mod plugins;
pub mod posts;
pub mod preview;
pub mod profile;
pub mod publish_date;
pub mod redirects;
mod routes;
pub use media_holders::reconcile_media_usage;
pub use routes::api_routes;
mod session;
pub(crate) use session::caller_of;
mod setting_refs;
mod setting_store;
pub mod settings;
pub mod site_files;
pub mod terms;
pub mod theme_settings;
pub mod themes;
pub mod trash;
pub mod users;
pub mod widgets;

#[cfg(test)]
pub(crate) mod tests;

/// Admin-side configuration carried on [`AppState`](crate::AppState). Its presence is what *enables*
/// the admin routes; when `None`, none of `/admin*` is mounted (a public-only
/// deployment). Injected by the composition root.
#[derive(Clone)]
pub struct AdminConfig {
    /// HMAC key that signs/verifies session tokens (from the `SecretStore`).
    pub signing_key: Arc<SigningKey>,
    /// The built wasm admin bundle dir (`xtask build-admin` output). When set, the
    /// SPA shell (`GET /admin`) + bundle (`/_fp/admin`) are served; the API works
    /// regardless (so it is testable without a built bundle).
    pub bundle_dir: Option<std::path::PathBuf>,
    /// Whether the session cookie carries `Secure` (HTTPS-only). Default true;
    /// local plain-HTTP dev opts out so the browser will store the cookie.
    pub cookie_secure: bool,
    /// Session lifetime in milliseconds (cookie Max-Age + token `exp`).
    pub session_ttl_ms: i64,
}

/// The authenticated caller, extracted from the session cookie (or, on the MCP
/// endpoint, from an API token). Its presence in a handler signature is the auth gate:
/// no valid credential → the request is rejected with 401 before the handler body runs.
#[derive(Debug, Clone)]
pub struct AuthedUser {
    pub id: ObjectId,
    /// The user's role as stored NOW (read on this request), not as it was at login.
    pub role: Role,
    /// The login name (`User.slug`).
    pub username: String,
    pub display_name: String,
    /// How this request authenticated. Never used to allow or refuse anything (a token
    /// acts with its user's role); recorded in theme history and the audit trail.
    pub credential: Credential,
}

impl AuthedUser {
    /// This caller as history records them: the user, the name shown (the display
    /// name, or the login name when that is empty) and the credential.
    pub fn actor(&self) -> Actor {
        let name = if self.display_name.trim().is_empty() {
            self.username.clone()
        } else {
            self.display_name.clone()
        };
        Actor {
            user: self.id,
            name,
            credential: self.credential.clone(),
        }
    }

    /// Authorize theme editing: a [`ThemeEditor`] if this caller's role holds
    /// [`Capability::ManageThemes`] (Administrators, by session or token alike), else
    /// 403. Every theme-editing route and MCP tool goes through this, and the theme
    /// services take the `ThemeEditor` it returns.
    pub fn theme_editor(&self) -> Result<ThemeEditor, AdminError> {
        ThemeEditor::authorize(self.actor(), self.role).map_err(|_| AdminError::Forbidden)
    }

    /// Authorize an action: `Ok` iff this user's role grants `cap`, else 403.
    pub(crate) fn require(&self, cap: Capability) -> Result<(), AdminError> {
        if self.role.has(cap) {
            Ok(())
        } else {
            Err(AdminError::Forbidden)
        }
    }

    /// Whether this user is the author of content whose `author` link is `author`.
    /// An unattributed (null-author) post is owned by nobody.
    pub(crate) fn owns(&self, author: Option<ObjectId>) -> bool {
        author == Some(self.id)
    }

    /// Whether this user may act on OTHERS' content (Editor+). Used to widen the post
    /// list to every author and to gate null-author backfill (only a user who can edit
    /// others' content may claim an orphaned post).
    pub(crate) fn can_edit_others(&self) -> bool {
        self.role.has(Capability::EditOthersContent)
    }

    /// Authorize *editing* a post whose author link is `author`: allowed iff this user
    /// can edit others' content (any post) OR can edit own content and owns this one.
    /// A user with neither (e.g. a Subscriber) is forbidden. Ownership of a null-author
    /// post is nobody's, so only an [`can_edit_others`](Self::can_edit_others) user may
    /// touch one.
    pub(crate) fn require_edit(&self, author: Option<ObjectId>) -> Result<(), AdminError> {
        let allowed = self.role.has(Capability::EditOthersContent)
            || (self.role.has(Capability::EditOwnContent) && self.owns(author));
        if allowed {
            Ok(())
        } else {
            Err(AdminError::Forbidden)
        }
    }

    /// Authorize access to a SPECIFIC post (`get_one`/`save`), masking a denial as
    /// **404 Not Found** instead of 403. Semantics are identical to
    /// [`require_edit`](Self::require_edit) (Editor+ any post, lower role only their
    /// own); only the *denial code* differs. Answering "not found" for an existent but
    /// unowned post keeps the id-addressed endpoints from becoming an existence oracle
    /// — a lower role can't distinguish another author's (unpublished) draft from a
    /// nonexistent id, which is exactly what the scoped list view already hides. An
    /// Editor is never denied here, so they still see a genuine 404 only for a truly
    /// missing post.
    pub(crate) fn require_post_access(&self, author: Option<ObjectId>) -> Result<(), AdminError> {
        self.require_edit(author).map_err(|_| AdminError::NotFound)
    }

    /// Authorize a *publish* act (moving content into or out of a published state) on a
    /// post whose author link is `author`: allowed iff this user can publish others'
    /// content OR can publish own content and owns this one. This is what separates a
    /// Contributor (may edit own drafts, may NOT publish) from an Author (may publish
    /// own) and an Editor (may publish anyone's).
    pub(crate) fn require_publish(&self, author: Option<ObjectId>) -> Result<(), AdminError> {
        let allowed = self.role.has(Capability::PublishOthersContent)
            || (self.role.has(Capability::PublishOwnContent) && self.owns(author));
        if allowed {
            Ok(())
        } else {
            Err(AdminError::Forbidden)
        }
    }
}

/// The admin API's uniform error type (mirrors [`island::ApiError`](crate::island)
/// with auth statuses added). Internal causes are logged, never serialized.
#[derive(Debug)]
pub enum AdminError {
    /// 400 — a client input problem; the message is author-controlled + safe.
    BadRequest(String),
    /// 401 — no / invalid session.
    Unauthorized,
    /// 403 — authenticated but the role lacks the capability.
    Forbidden,
    /// 403 with a message saying who may do it (the import services name the role);
    /// the message is client-safe.
    ForbiddenBecause(String),
    /// 404 — no such resource.
    NotFound,
    /// 404 with a message saying what is missing (the theme services name the theme,
    /// revision or file); the message is client-safe.
    NotFoundBecause(String),
    /// 409 — the request conflicts with existing state (e.g. a slug already taken).
    Conflict(String),
    /// 500 — a backend fault; the cause is logged, the client gets a generic body.
    Internal(CoreError),
    /// A [`BadRequest`](Self::BadRequest) or [`Conflict`](Self::Conflict) attributed
    /// to ONE request field — named by its JSON key (`"slug"`, `"status"`, …) — so a
    /// client can mark the field that failed instead of guessing. Built only by
    /// [`AdminError::on_field`]; the status and message are the wrapped error's.
    Field {
        field: Cow<'static, str>,
        error: Box<AdminError>,
    },
    /// A [`BadRequest`](Self::BadRequest) or [`Conflict`](Self::Conflict) with the
    /// problems found, each with its file and line where it has one (theme validation
    /// failures, `docs/design/theme-editing-surface.md` section 7.2). Built only by
    /// [`AdminError::with_problems`]; the status and message are the wrapped error's.
    Problems {
        problems: Vec<Issue>,
        error: Box<AdminError>,
    },
}

impl AdminError {
    /// Attribute this error to the request field `field` (its JSON key). Only an
    /// input problem — a 400 or 409 — names a field; any other error (auth, 404, an
    /// internal fault) passes through untouched, and an error already attributed
    /// keeps its original, more precise field.
    pub(super) fn on_field(self, field: impl Into<Cow<'static, str>>) -> Self {
        match self {
            AdminError::BadRequest(_) | AdminError::Conflict(_) | AdminError::Problems { .. } => {
                AdminError::Field {
                    field: field.into(),
                    error: Box::new(self),
                }
            }
            other => other,
        }
    }

    /// Attach `problems` to this input problem (a 400 or 409). Any other error passes
    /// through untouched, and an empty list attaches nothing.
    pub(crate) fn with_problems(self, problems: Vec<Issue>) -> Self {
        if problems.is_empty() {
            return self;
        }
        match self {
            AdminError::Field { field, error } => AdminError::Field {
                field,
                error: Box::new(error.with_problems(problems)),
            },
            AdminError::BadRequest(_) | AdminError::Conflict(_) => AdminError::Problems {
                problems,
                error: Box::new(self),
            },
            other => other,
        }
    }

    /// The error's parts as both wire shapes carry them: the field it is attributed to,
    /// the problems found, and the underlying error (which gives the status and message).
    pub(crate) fn into_parts(self) -> (Option<Cow<'static, str>>, Vec<Issue>, AdminError) {
        match self {
            AdminError::Field { field, error } => {
                let (inner, problems, error) = error.into_parts();
                (inner.or(Some(field)), problems, error)
            }
            AdminError::Problems { problems, error } => {
                let (field, mut more, error) = error.into_parts();
                more.splice(0..0, problems);
                (field, more, error)
            }
            other => (None, Vec::new(), other),
        }
    }
}

/// [`AdminError::on_field`] for a whole `Result`: `validate_slug(s).on_field("slug")?`.
pub(super) trait OnField<T> {
    fn on_field(self, field: &'static str) -> Result<T, AdminError>;
}

impl<T> OnField<T> for Result<T, AdminError> {
    fn on_field(self, field: &'static str) -> Result<T, AdminError> {
        self.map_err(|e| e.on_field(field))
    }
}

impl From<CoreError> for AdminError {
    fn from(err: CoreError) -> Self {
        match err {
            CoreError::NotFound { .. } => AdminError::NotFound,
            // The store refused a delete of something still linked (media in use): a
            // conflict with existing state, never a fault. The media delete answers it with
            // the uses named; this is the plain answer for any other path.
            denied @ CoreError::DeleteDenied { .. } => AdminError::Conflict(denied.to_string()),
            other => AdminError::Internal(other),
        }
    }
}

/// The error wire body: `{ "error": "…" }`, plus `"field"` (the failing request
/// field's JSON key, or the theme file a refusal is about) when the error is attributed
/// to one, and `"problems"` (`{severity, check, path?, line?, page?, message}`) when
/// it carries them.
#[derive(Serialize)]
struct ErrorBody {
    error: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    field: Option<Cow<'static, str>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    problems: Vec<Issue>,
}

impl IntoResponse for AdminError {
    fn into_response(self) -> Response {
        let (field, problems, error) = self.into_parts();
        let (status, message) = error.status_and_message();
        (
            status,
            Json(ErrorBody {
                error: message,
                field,
                problems,
            }),
        )
            .into_response()
    }
}

impl AdminError {
    /// The HTTP status and client-safe message (an internal cause is logged here and
    /// never serialized).
    pub(crate) fn status_and_message(self) -> (StatusCode, String) {
        match self {
            AdminError::BadRequest(m) => (StatusCode::BAD_REQUEST, m),
            AdminError::Unauthorized => (StatusCode::UNAUTHORIZED, "not signed in".to_owned()),
            AdminError::Forbidden => (
                StatusCode::FORBIDDEN,
                "you don't have access to that".to_owned(),
            ),
            AdminError::ForbiddenBecause(m) => (StatusCode::FORBIDDEN, m),
            AdminError::NotFound => (StatusCode::NOT_FOUND, "not found".to_owned()),
            AdminError::NotFoundBecause(m) => (StatusCode::NOT_FOUND, m),
            AdminError::Conflict(m) => (StatusCode::CONFLICT, m),
            AdminError::Internal(err) => {
                tracing::error!(error = %err, "admin API internal error");
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "internal error".to_owned(),
                )
            }
            AdminError::Field { error, .. } | AdminError::Problems { error, .. } => {
                error.status_and_message()
            }
        }
    }
}

/// JSON body extractor mapping axum's [`JsonRejection`] into the uniform
/// [`AdminError`] contract (the admin counterpart of `island::ApiJson`).
pub struct AdminJson<T>(pub T);

impl<T, S> axum::extract::FromRequest<S> for AdminJson<T>
where
    Json<T>: axum::extract::FromRequest<S, Rejection = JsonRejection>,
    S: Send + Sync,
{
    type Rejection = AdminError;

    async fn from_request(req: Request, state: &S) -> Result<Self, Self::Rejection> {
        match Json::<T>::from_request(req, state).await {
            Ok(Json(value)) => Ok(AdminJson(value)),
            Err(rejection) => Err(AdminError::BadRequest(format!(
                "invalid request body: {rejection}"
            ))),
        }
    }
}

/// The SPA shell (`GET /admin`): a minimal HTML page that boots the wasm admin
/// bundle. The bundle mounts the rinch app (which then handles login + editing).
pub async fn shell() -> Html<&'static str> {
    Html(SHELL_HTML)
}

/// `GET /admin/` → 301 to the canonical `/admin`, carrying any query string across (the same
/// canonical-URL normalization the page fallback applies to `/page/1`).
pub async fn redirect_to_shell(uri: axum::http::Uri) -> Response {
    let location = match uri.query() {
        Some(q) if !q.is_empty() => format!("/admin?{q}"),
        _ => "/admin".to_owned(),
    };
    (
        StatusCode::MOVED_PERMANENTLY,
        [(axum::http::header::LOCATION, location)],
    )
        .into_response()
}

const SHELL_HTML: &str = r#"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8" />
<meta name="viewport" content="width=device-width, initial-scale=1" />
<title>Ferropress · admin</title>
<style>
  html, body { margin: 0; padding: 0; background: #EEEFEA; }
  #fp-admin-boot {
    font: 500 0.8rem/1.4 ui-monospace, monospace; letter-spacing: .12em;
    text-transform: uppercase; color: #6B6F76;
    display: grid; place-items: center; min-height: 100vh;
  }
</style>
</head>
<body>
<div id="fp-admin-boot">Loading the composing room…</div>
<script type="module">
  import init from '/_fp/admin/ferropress_admin.js';
  init({ module_or_path: '/_fp/admin/ferropress_admin_bg.wasm' })
    .then(() => { const b = document.getElementById('fp-admin-boot'); if (b) b.remove(); });
</script>
</body>
</html>
"#;

/// Reconcile a to-one relation `edge` to point at `target` (`None` clears it).
/// Fail-safe ordering — link the new target FIRST, then unlink any stale one — so
/// a mid-op fault never leaves the relation empty. The single idiom behind every
/// admin to-one link (a page's `parent`/`featured_media`, a menu item's `parent`).
pub(crate) async fn reconcile_to_one(
    store: &Arc<dyn RhypeStore>,
    edge: &Edge,
    target: Option<ObjectId>,
) -> Result<(), AdminError> {
    let existing = store.get_links(edge).await?;
    if existing.len() == 1 && Some(existing[0].0) == target {
        return Ok(());
    }
    if let Some(t) = target {
        store.link(edge, t, FieldMap::new()).await?;
    }
    for (old, _) in existing {
        if Some(old) != target {
            store.unlink(edge, old).await?;
        }
    }
    Ok(())
}
