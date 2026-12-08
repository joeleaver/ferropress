//! The comment moderation service: every rule and write behind the admin Comments API,
//! callable by any admin surface (the HTTP handlers in [`super`], and MCP's comment
//! tools) with the caller's [`AuthedUser`]. The capability check
//! ([`Capability::CommentModerate`], Editor and up) is here, not in a handler.

use ferropress_core::id_fence::delete_retiring_id;
use ferropress_core::role::Capability;
use ferropress_core::value::{FieldMap, Object, ObjectId, TypeName, Value};
use ferropress_core::{COMMENT_TYPE, CommentStatus, Edge, PAGE_TYPE, POST_TYPE};

use super::rows::{
    load_all, meta_with_prior, one_row, parse_status, prior_of, sort_newest_first, status_of,
    to_rows,
};
use super::transitions::{Action, Plan, plan};
use super::{CommentCounts, CommentPage, CommentRow, DEFAULT_PER_PAGE, ListQuery, MAX_PER_PAGE};
use crate::AppState;
use crate::admin::{AdminError, AuthedUser, reconcile_to_one};

/// One page of the comments in `query.status` (default `pending`), newest first, with the
/// per-status counts.
pub async fn list(
    state: &AppState,
    who: &AuthedUser,
    query: &ListQuery,
) -> Result<CommentPage, AdminError> {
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

    let all = load_all(state).await?;
    let counts = CommentCounts::tally(&all);
    let mut matching: Vec<Object> = all.into_iter().filter(|c| status_of(c) == status).collect();
    let total = matching.len();
    sort_newest_first(&mut matching);
    let window: Vec<Object> = matching
        .into_iter()
        .skip((page - 1).saturating_mul(per_page))
        .take(per_page)
        .collect();
    let comments = to_rows(state, &window).await?;

    Ok(CommentPage {
        status: status.as_str(),
        comments,
        total,
        page,
        per_page,
        counts,
    })
}

/// How many comments are in each status.
pub async fn counts(state: &AppState, who: &AuthedUser) -> Result<CommentCounts, AdminError> {
    who.require(Capability::CommentModerate)?;
    Ok(CommentCounts::tally(&load_all(state).await?))
}

/// Apply one moderation action ([`super::transitions`] has the rules) and answer the
/// comment's row as it now stands. A move the rules refuse is a conflict.
pub async fn moderate(
    state: &AppState,
    who: &AuthedUser,
    id: u64,
    action: Action,
) -> Result<CommentRow, AdminError> {
    who.require(Capability::CommentModerate)?;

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
    one_row(state, &next).await
}

/// Delete a comment for good. Only a comment in the trash may be deleted (a conflict
/// otherwise), so a permanent delete is always a second, deliberate step.
///
/// Replies are kept: `Comment.parent` is `@on_delete(cascade)`, so deleting a comment
/// would otherwise delete every reply under it — other people's comments, possibly
/// approved and public. Each direct reply is first re-attached to the deleted comment's
/// own parent (top level when it had none), as WordPress does.
pub async fn delete(state: &AppState, who: &AuthedUser, id: u64) -> Result<(), AdminError> {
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
    for reply in replies_of(state, &obj).await? {
        reconcile_to_one(&state.store, &edge(reply, "parent"), grandparent).await?;
    }
    // Retired, never reused: a reply form or an agent that still names this comment can't
    // come to mean the next one (`ferropress_core::id_fence`).
    delete_retiring_id(state.store.as_ref(), &comment_type, obj.id).await?;
    Ok(())
}

/// The direct replies to `comment`: the comments on the same post or page whose `parent`
/// is it. `Comment.parent` has no inverse edge, so this reads the thread through the
/// target's `comments` inverse and checks each one's parent in one batched read.
async fn replies_of(state: &AppState, comment: &Object) -> Result<Vec<ObjectId>, AdminError> {
    let comment_type = TypeName::from(COMMENT_TYPE);
    let mut thread: Vec<ObjectId> = Vec::new();
    for (field, target_type) in [("post", POST_TYPE), ("page", PAGE_TYPE)] {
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
