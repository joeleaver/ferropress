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

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};

use ferropress_core::role::Capability;
use ferropress_core::value::{FieldMap, Object, ObjectId, TypeName, Value};
use ferropress_core::{COMMENT_TYPE, CommentStatus, Edge};

use super::{AdminError, AuthedUser, reconcile_to_one};
use crate::AppState;

mod rows;
mod transitions;

pub use rows::{CommentCounts, CommentRow, CommentTarget};
use rows::{
    load_all, meta_with_prior, one_row, parse_status, prior_of, sort_newest_first, status_of,
    to_rows,
};
use transitions::{Action, Plan, plan};

/// Rows per page when the client doesn't say.
const DEFAULT_PER_PAGE: usize = 20;
/// The most rows one page may ask for.
const MAX_PER_PAGE: usize = 100;

/// `GET /admin/api/comments` query.
#[derive(Deserialize)]
pub struct ListQuery {
    /// `pending` (default), `approved`, `spam` or `trash`.
    #[serde(default)]
    status: Option<String>,
    /// 1-based.
    #[serde(default)]
    page: Option<usize>,
    #[serde(default)]
    per_page: Option<usize>,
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
    who.require(Capability::CommentModerate)?;

    let status = match query.status.as_deref().map(str::trim) {
        None | Some("") => CommentStatus::Pending,
        Some(s) => parse_status(s).ok_or_else(|| {
            AdminError::BadRequest(format!(
                "unknown comment status {s:?} (expected pending, approved, spam or trash)"
            ))
        })?,
    };
    let page = query.page.unwrap_or(1);
    if page == 0 {
        return Err(AdminError::BadRequest("`page` starts at 1".to_owned()));
    }
    let per_page = query.per_page.unwrap_or(DEFAULT_PER_PAGE);
    if !(1..=MAX_PER_PAGE).contains(&per_page) {
        return Err(AdminError::BadRequest(format!(
            "`per_page` must be between 1 and {MAX_PER_PAGE}"
        )));
    }

    let all = load_all(&state).await?;
    let counts = CommentCounts::tally(&all);
    let mut matching: Vec<Object> = all.into_iter().filter(|c| status_of(c) == status).collect();
    let total = matching.len();
    sort_newest_first(&mut matching);
    let window: Vec<Object> = matching
        .into_iter()
        .skip((page - 1).saturating_mul(per_page))
        .take(per_page)
        .collect();
    let comments = to_rows(&state, &window).await?;

    Ok(Json(CommentPage {
        status: status.as_str(),
        comments,
        total,
        page,
        per_page,
        counts,
    }))
}

/// `GET /admin/api/comments/counts` — the per-status counts.
pub async fn counts(
    State(state): State<AppState>,
    who: AuthedUser,
) -> Result<Json<CommentCounts>, AdminError> {
    who.require(Capability::CommentModerate)?;
    Ok(Json(CommentCounts::tally(&load_all(&state).await?)))
}

/// `POST /admin/api/comments/{id}/{action}` — apply one moderation action and answer the
/// comment's row as it now stands.
pub async fn moderate(
    State(state): State<AppState>,
    who: AuthedUser,
    Path((id, action)): Path<(u64, String)>,
) -> Result<Json<CommentRow>, AdminError> {
    who.require(Capability::CommentModerate)?;
    let action = Action::parse(&action).ok_or_else(|| {
        AdminError::BadRequest(format!(
            "unknown action {action:?} (expected approve, unapprove, spam, trash or restore)"
        ))
    })?;

    let comment_type = TypeName::from(COMMENT_TYPE);
    let _guard = state.comment_lock.lock().await;
    let obj = state.store.get(&comment_type, ObjectId(id)).await?;
    let next = match plan(action, status_of(&obj), prior_of(&obj)) {
        Err(reason) => return Err(AdminError::Conflict(reason.to_owned())),
        Ok(Plan::Unchanged) => obj,
        Ok(Plan::Move { to, remember }) => {
            // One write: status and the remembered prior land together, so the change
            // feed carries exactly one event per moderation action.
            let mut patch = FieldMap::new();
            patch.insert("status".to_owned(), Value::String(to.as_str().to_owned()));
            patch.insert(
                "meta".to_owned(),
                Value::Json(meta_with_prior(&obj, remember)),
            );
            state.store.update(&comment_type, obj.id, patch).await?;
            state.store.get(&comment_type, obj.id).await?
        }
    };
    Ok(Json(one_row(&state, &next).await?))
}

/// `DELETE /admin/api/comments/{id}` — delete a comment for good. Only a comment in the
/// trash may be deleted (409 otherwise), so a permanent delete is always a second,
/// deliberate step.
///
/// Replies are kept: `Comment.parent` is `@on_delete(cascade)`, so deleting a comment
/// would otherwise delete every reply under it — other people's comments, possibly
/// approved and public. Each direct reply is first re-attached to the deleted comment's
/// own parent (top level when it had none), as WordPress does.
pub async fn delete(
    State(state): State<AppState>,
    who: AuthedUser,
    Path(id): Path<u64>,
) -> Result<StatusCode, AdminError> {
    who.require(Capability::CommentModerate)?;

    let comment_type = TypeName::from(COMMENT_TYPE);
    let _guard = state.comment_lock.lock().await;
    let obj = state.store.get(&comment_type, ObjectId(id)).await?;
    if status_of(&obj) != CommentStatus::Trash {
        return Err(AdminError::Conflict(
            "only a comment in the trash can be deleted permanently".to_owned(),
        ));
    }

    let edge = |id: ObjectId, field: &str| Edge {
        type_name: comment_type.clone(),
        id,
        field: field.to_owned(),
    };
    let grandparent = state
        .store
        .get_links(&edge(obj.id, "parent"))
        .await?
        .first()
        .map(|(gp, _)| *gp);
    for reply in replies_of(&state, &obj).await? {
        reconcile_to_one(&state.store, &edge(reply, "parent"), grandparent).await?;
    }
    state.store.delete(&comment_type, obj.id).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// The direct replies to `comment`: the comments on the same post or page whose `parent`
/// is it. `Comment.parent` has no inverse edge, so this reads the thread through the
/// target's `comments` inverse and checks each one's parent in one batched read.
async fn replies_of(state: &AppState, comment: &Object) -> Result<Vec<ObjectId>, AdminError> {
    let comment_type = TypeName::from(COMMENT_TYPE);
    let mut thread: Vec<ObjectId> = Vec::new();
    for (field, target_type) in [
        ("post", ferropress_core::POST_TYPE),
        ("page", ferropress_core::PAGE_TYPE),
    ] {
        let targets = state
            .store
            .get_links(&Edge {
                type_name: comment_type.clone(),
                id: comment.id,
                field: field.to_owned(),
            })
            .await?;
        for (target, _) in targets {
            let siblings = state
                .store
                .get_links(&Edge {
                    type_name: TypeName::from(target_type),
                    id: target,
                    field: "comments".to_owned(),
                })
                .await?;
            thread.extend(siblings.into_iter().map(|(sibling, _)| sibling));
        }
    }
    thread.retain(|sibling| *sibling != comment.id);
    if thread.is_empty() {
        return Ok(Vec::new());
    }
    let parents = state
        .store
        .get_links_many(&comment_type, &thread, "parent")
        .await?;
    Ok(thread
        .into_iter()
        .zip(parents)
        .filter(|(_, parent)| parent.contains(&comment.id))
        .map(|(reply, _)| reply)
        .collect())
}
