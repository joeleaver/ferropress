//! A user's authored content (posts and pages), and deleting a user.
//!
//! `Post.author` and `Page.author` are `@on_delete(deny)`: the store refuses to
//! delete a user who still authors anything, so content is never left with a
//! dangling or silently cleared byline. Deleting such a user therefore needs a
//! decision, made the WordPress way: name another user (`reassign_to`) and every
//! post and page (trash included) is attributed to them first, or the delete is
//! refused (409) and says how much content is at stake. Content is never deleted
//! along with its author.
//!
//! Their comments and revisions keep existing with no author, and media they
//! uploaded loses its `uploaded_by` link (those edges are `@on_delete(remove)`).

use std::collections::HashMap;

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use serde::Deserialize;

use ferropress_core::error::CoreError;
use ferropress_core::query::Edge;
use ferropress_core::role::Capability;
use ferropress_core::value::{FieldMap, Object, ObjectId, TypeName, Value, now_millis};
use ferropress_core::{PAGE_TYPE, POST_TYPE, USER_TYPE};

use super::super::session::role_of;
use super::super::{AdminError, AuthedUser, reconcile_to_one};
use super::{ensure_not_last_admin, lock_as_admin};
use crate::AppState;
use crate::fields::{datetime_field, str_field};

/// The content types that carry a `@on_delete(deny)` `author` link.
const AUTHORED_TYPES: [&str; 2] = [POST_TYPE, PAGE_TYPE];

/// `DELETE /admin/api/users/{id}` query.
#[derive(Deserialize)]
pub struct DeleteQuery {
    /// The user to give the deleted user's posts and pages to.
    #[serde(default)]
    pub reassign_to: Option<u64>,
}

/// `DELETE /admin/api/users/{id}[?reassign_to=N]` — delete an account (204).
///
/// Refused when it is the caller's own account (400) or the last Administrator
/// (409). A user who authors posts or pages needs `reassign_to`: without it the
/// answer is a 409 on `reassign_to` saying how many; with it, that content is
/// attributed to the named user, then the account is deleted. The deleted user's
/// open sessions fail on their next request (the extractor finds no user).
pub async fn delete(
    State(state): State<AppState>,
    who: AuthedUser,
    Path(id): Path<u64>,
    Query(query): Query<DeleteQuery>,
) -> Result<StatusCode, AdminError> {
    who.require(Capability::ManageUsers)?;
    let id = ObjectId(id);
    if id == who.id {
        return Err(AdminError::BadRequest(
            "you can't delete your own account".to_owned(),
        ));
    }
    if query.reassign_to == Some(id.0) {
        return Err(AdminError::BadRequest(
            "choose a different user to give the content to".to_owned(),
        )
        .on_field("reassign_to"));
    }

    let _guard = lock_as_admin(&state, &who).await?;
    let user_type = TypeName::from(USER_TYPE);
    let target = state.store.get(&user_type, id).await?;
    ensure_not_last_admin(&state, role_of(&target)?, "delete").await?;
    let heir = match query.reassign_to {
        Some(heir) => match state.store.get(&user_type, ObjectId(heir)).await {
            Ok(_) => Some(ObjectId(heir)),
            Err(CoreError::NotFound { .. }) => {
                return Err(AdminError::BadRequest(format!("there is no user {heir}"))
                    .on_field("reassign_to"));
            }
            Err(other) => return Err(AdminError::Internal(other)),
        },
        None => None,
    };

    let authored = authored_by(&state, id).await?;
    if !authored.is_empty() {
        let Some(heir) = heir else {
            let name = str_field(&target, "display_name").unwrap_or_default();
            return Err(AdminError::Conflict(format!(
                "{name} is the author of {}. Choose who to give it to.",
                describe(&authored)
            ))
            .on_field("reassign_to"));
        };
        for (type_name, row) in &authored {
            reassign(&state, type_name, row, heir).await?;
        }
    }

    match state.store.delete(&user_type, id).await {
        Ok(()) => Ok(StatusCode::NO_CONTENT),
        Err(CoreError::NotFound { .. }) => Err(AdminError::NotFound),
        Err(err) => {
            // The store refuses while any author link remains. Content written
            // between the reassignment and the delete (by the user being deleted,
            // through an editor that was already open) lands here: say so rather
            // than report a fault. Anything else is a real fault.
            if authored_by(&state, id)
                .await
                .is_ok_and(|rest| !rest.is_empty())
            {
                Err(AdminError::Conflict(
                    "they saved new content while being deleted; try again".to_owned(),
                ))
            } else {
                Err(AdminError::Internal(err))
            }
        }
    }
}

/// Make `heir` the author of `row`, then re-save its timestamp unchanged: link
/// changes emit no change event, and the update's event is what makes the regen
/// loop re-render the page with its new byline.
async fn reassign(
    state: &AppState,
    type_name: &TypeName,
    row: &Object,
    heir: ObjectId,
) -> Result<(), AdminError> {
    let edge = Edge {
        type_name: type_name.clone(),
        id: row.id,
        field: "author".to_owned(),
    };
    reconcile_to_one(&state.store, &edge, Some(heir)).await?;
    let stamp = datetime_field(row, "updated_at")
        .or_else(|| datetime_field(row, "created_at"))
        .unwrap_or_else(now_millis);
    let patch = FieldMap::from([("updated_at".to_owned(), Value::DateTime(stamp))]);
    state.store.update(type_name, row.id, patch).await?;
    Ok(())
}

/// Every post and page whose author is `user`.
async fn authored_by(
    state: &AppState,
    user: ObjectId,
) -> Result<Vec<(TypeName, Object)>, AdminError> {
    let mut out = Vec::new();
    for type_name in AUTHORED_TYPES {
        let ty = TypeName::from(type_name);
        let rows = state.store.scan(&ty).await?;
        let ids: Vec<ObjectId> = rows.iter().map(|r| r.id).collect();
        let authors = state.store.get_links_many(&ty, &ids, "author").await?;
        for (row, links) in rows.into_iter().zip(authors) {
            if links.contains(&user) {
                out.push((ty.clone(), row));
            }
        }
    }
    Ok(out)
}

/// `(posts, pages)` authored by `user`.
pub(super) async fn count_for(
    state: &AppState,
    user: ObjectId,
) -> Result<(usize, usize), AdminError> {
    Ok(count_all(state).await?.remove(&user).unwrap_or((0, 0)))
}

/// `(posts, pages)` per author, for every user who authors anything. One scan and
/// one batched link read per type.
pub(super) async fn count_all(
    state: &AppState,
) -> Result<HashMap<ObjectId, (usize, usize)>, AdminError> {
    let mut counts: HashMap<ObjectId, (usize, usize)> = HashMap::new();
    for type_name in AUTHORED_TYPES {
        let ty = TypeName::from(type_name);
        let ids: Vec<ObjectId> = state.store.scan(&ty).await?.iter().map(|r| r.id).collect();
        for links in state.store.get_links_many(&ty, &ids, "author").await? {
            for author in links {
                let entry = counts.entry(author).or_default();
                if type_name == POST_TYPE {
                    entry.0 += 1;
                } else {
                    entry.1 += 1;
                }
            }
        }
    }
    Ok(counts)
}

/// "3 posts and 1 page" for a set of authored rows.
fn describe(authored: &[(TypeName, Object)]) -> String {
    let posts = authored
        .iter()
        .filter(|(ty, _)| ty.as_str() == POST_TYPE)
        .count();
    let pages = authored.len() - posts;
    let plural = |n: usize, one: &str| {
        if n == 1 {
            format!("1 {one}")
        } else {
            format!("{n} {one}s")
        }
    };
    match (posts, pages) {
        (0, n) => plural(n, "page"),
        (n, 0) => plural(n, "post"),
        (p, n) => format!("{} and {}", plural(p, "post"), plural(n, "page")),
    }
}
