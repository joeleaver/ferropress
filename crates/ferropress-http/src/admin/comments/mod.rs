//! Comment moderation — the WordPress *Comments* screen, backend half.
//!
//! Public visitors leave comments through the island API (`island/comments.rs`), which
//! holds each one `pending`. These endpoints are how a moderator (Editor+,
//! [`Capability::CommentModerate`]) works that queue:
//!
//! * `GET /admin/api/comments?status=pending&page=1&per_page=20` — one page of the
//!   comments in a status, newest first, each with the post or page it was left on, plus
//!   the per-status counts the screen's tabs show.
//! * `GET /admin/api/comments/counts` — just the counts (the nav's pending badge).
//! * `POST /admin/api/comments/{id}/{action}` — `approve`, `unapprove`, `spam`, `trash`,
//!   `restore` (rules in [`transitions`]); answers the updated row.
//! * `DELETE /admin/api/comments/{id}` — permanent delete, only from the trash.
//!
//! ## Visibility follows the status write
//!
//! The public thread is read live: the comments island lists `approved` comments straight
//! from the store on every request, so an approval shows on the post at once and an
//! unapproval hides it at once, with no page to regenerate. The one prerendered surface
//! that shows comments — the Recent Comments widget — is rebuilt by the regen loop off the
//! change feed: the status update is an ordinary field write, so the feed carries it and
//! the loop refreshes the widget board (`ServeEngine::refresh_widgets`).
//!
//! ## Concurrency
//!
//! Every write runs under [`AppState::comment_lock`], so a status check and the write it
//! guards can't interleave with another moderator's. Actions are idempotent where that is
//! meaningful (approving an approved comment is a no-op), so two moderators converge.
//!
//! The handlers only parse the request and shape the response; every rule, write and the
//! capability check live in [`service`], the layer MCP's comment tools call too.

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};

use super::{AdminError, AuthedUser};
use crate::AppState;

pub mod create;
mod rows;
pub mod service;
mod transitions;

pub use rows::{CommentCounts, CommentRow, CommentTarget};
pub use transitions::Action;

/// Rows per page when the client doesn't say.
pub const DEFAULT_PER_PAGE: usize = 20;
/// The most rows one page may ask for.
pub const MAX_PER_PAGE: usize = 100;

/// `GET /admin/api/comments` query.
#[derive(Deserialize, Default)]
pub struct ListQuery {
    /// `pending` (default), `approved`, `spam` or `trash`.
    #[serde(default)]
    pub status: Option<String>,
    /// 1-based.
    #[serde(default)]
    pub page: Option<usize>,
    #[serde(default)]
    pub per_page: Option<usize>,
}

/// `GET /admin/api/comments` response.
#[derive(Serialize)]
pub struct CommentPage {
    pub status: &'static str,
    pub comments: Vec<CommentRow>,
    /// Comments in `status` across all pages.
    pub total: usize,
    pub page: usize,
    pub per_page: usize,
    pub counts: CommentCounts,
}

/// `GET /admin/api/comments` — one page of the comments in `status`, newest first.
pub async fn list(
    State(state): State<AppState>,
    who: AuthedUser,
    Query(query): Query<ListQuery>,
) -> Result<Json<CommentPage>, AdminError> {
    Ok(Json(service::list(&state, &who, &query).await?))
}

/// `GET /admin/api/comments/counts` — the per-status counts.
pub async fn counts(
    State(state): State<AppState>,
    who: AuthedUser,
) -> Result<Json<CommentCounts>, AdminError> {
    Ok(Json(service::counts(&state, &who).await?))
}

/// `POST /admin/api/comments/{id}/{action}` — apply one moderation action and answer the
/// comment's row as it now stands.
pub async fn moderate(
    State(state): State<AppState>,
    who: AuthedUser,
    Path((id, action)): Path<(u64, String)>,
) -> Result<Json<CommentRow>, AdminError> {
    let action = Action::parse(&action).ok_or_else(|| {
        AdminError::BadRequest(format!(
            "unknown action {action:?} (expected approve, unapprove, spam, trash or restore)"
        ))
    })?;
    Ok(Json(service::moderate(&state, &who, id, action).await?))
}

/// `DELETE /admin/api/comments/{id}` — delete a trashed comment for good
/// ([`service::delete`]).
pub async fn delete(
    State(state): State<AppState>,
    who: AuthedUser,
    Path(id): Path<u64>,
) -> Result<StatusCode, AdminError> {
    service::delete(&state, &who, id).await?;
    Ok(StatusCode::NO_CONTENT)
}
