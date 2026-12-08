//! The trash for posts and pages (WordPress's Trash): move an entry to it, restore it, or
//! delete it for good. Shared by the Posts and Pages services; the admin's HTTP routes and
//! the MCP tools both call these, as the caller's [`AuthedUser`].
//!
//! * **Trash** sets `status = trashed` and stamps `deleted_at`. The entry leaves the site at
//!   once: the regen loop sees a non-published status and evicts its page, and every
//!   listing, feed and sitemap is publish-gated. A scheduled entry's pending publish is
//!   disarmed. Everything else (body, terms, featured image, comments, publish date) is
//!   kept, so a restore brings the entry back as it was.
//! * **Restore** returns it to `draft` (WordPress does the same since 5.6: a restored post
//!   never goes live again by surprise) and clears `deleted_at`.
//! * **Delete permanently** only takes an entry that is already in the trash, so it is
//!   always two deliberate steps. Its comments and revisions go with it (the schema's
//!   `@on_delete(cascade)`); the regen loop evicts its permalink off the Delete event. A
//!   page with child pages is refused: deleting it would strand their nested `/parent/child`
//!   permalinks, so its children are moved or deleted first. So is an entry that a menu,
//!   a setting or a widget still links to by id, which would be left as a broken link
//!   ([`refs`] has the details). The delete retires the entry's id
//!   ([`delete_retiring_id`]): the store never gives it to a new object, so a link to it
//!   that is written later (a stale editor, an id an agent cached) resolves to nothing,
//!   never to whatever is created next.
//!
//! A trashed entry keeps its slug: restoring it never has to rename it. A new entry wanting
//! that slug is told the slug is held by an entry in the trash (see
//! [`content_ops::taken_conflict`](super::content_ops::taken_conflict)).
//!
//! Who may: anyone who may edit the entry (Editor+ any, a lower role only their own; the
//! same 404 masking as the editor). Trashing a published, scheduled or private entry takes
//! it off the site, which is a publish act, so it also needs publish rights over it — as in
//! WordPress, a Contributor can't take an Editor's published post down by trashing it.
//! Deleting permanently an entry that carries a publish date (it has been live, or was set
//! to go live) needs publish rights too: it would take its readers' comments with it, so a
//! Contributor can't delete for good the post an Editor took down (WordPress's
//! `delete_published_posts`). Their own never-published drafts are theirs to delete.

mod refs;

use std::collections::HashMap;

use serde::Serialize;

use ferropress_core::PAGE_TYPE;
use ferropress_core::id_fence::delete_retiring_id;
use ferropress_core::publish::published_at;
use ferropress_core::query::Edge;
use ferropress_core::status::Status;
use ferropress_core::value::{FieldMap, Object, ObjectId, TypeName, Value};

use super::pages::hierarchy::children_of;
use super::publish_date;
use super::{AdminError, AuthedUser};
use crate::AppState;
use crate::fields::{datetime_field, str_field};

/// What a trash or restore stored.
#[derive(Debug, Serialize)]
pub struct TrashResponse {
    pub id: u64,
    /// `trashed` after a trash, `draft` after a restore.
    pub status: String,
    /// When it was moved to the trash (epoch millis); `null` once restored.
    pub trashed_at: Option<i64>,
}

/// What a permanent delete answers.
#[derive(Debug, Serialize)]
pub struct PurgeResponse {
    pub id: u64,
    pub deleted: bool,
}

/// Which content type an operation is on: its store type and the noun its messages use.
#[derive(Clone, Copy)]
pub(super) struct Kind {
    pub(super) type_name: &'static str,
    pub(super) noun: &'static str,
}

/// The entry's status, defaulting a missing or unknown one to `draft` as the editor does.
pub(super) fn status_of(obj: &Object) -> Status {
    str_field(obj, "status")
        .and_then(|s| serde_json::from_value(serde_json::Value::String(s)).ok())
        .unwrap_or(Status::Draft)
}

/// When an entry was moved to the trash, for a list row (`None` unless it is trashed).
pub(super) fn trashed_at(obj: &Object) -> Option<i64> {
    (status_of(obj) == Status::Trashed)
        .then(|| datetime_field(obj, "deleted_at"))
        .flatten()
}

/// The editor's save never moves an entry into or out of the trash: those go through
/// [`trash`] and [`restore`], which keep `deleted_at` and the scheduled publish right. And a
/// trashed entry is not edited in place (WordPress refuses that too): it is restored first.
pub(super) fn ensure_editable(kind: Kind, current: Status, next: Status) -> Result<(), AdminError> {
    let noun = kind.noun;
    if current == Status::Trashed {
        return Err(AdminError::Conflict(format!(
            "this {noun} is in the trash: restore it before editing it"
        )));
    }
    if next == Status::Trashed {
        return Err(AdminError::BadRequest(format!(
            "a save can't move a {noun} to the trash: use the trash action"
        ))
        .on_field("status"));
    }
    Ok(())
}

/// Load the entry and authorize `who` against its author, with the editor's 404 masking.
async fn load_authorized(
    state: &AppState,
    who: &AuthedUser,
    kind: Kind,
    id: u64,
) -> Result<(Object, Option<ObjectId>), AdminError> {
    let obj = state
        .store
        .get(&TypeName::from(kind.type_name), ObjectId(id))
        .await?;
    let author = state
        .store
        .get_links(&Edge {
            type_name: TypeName::from(kind.type_name),
            id: ObjectId(id),
            field: "author".to_owned(),
        })
        .await?
        .into_iter()
        .next()
        .map(|(author, _)| author);
    who.require_post_access(author)?;
    Ok((obj, author))
}

/// Move an entry to the trash. Already trashed: nothing changes (it answers as it is).
pub(super) async fn trash(
    state: &AppState,
    who: &AuthedUser,
    kind: Kind,
    id: u64,
) -> Result<TrashResponse, AdminError> {
    // Held across the read-check-write: a scheduled publish of this entry can't fire in
    // between and put it live after it was trashed.
    let _writes = publish_date::lock_writes(state).await;
    let (obj, author) = load_authorized(state, who, kind, id).await?;
    let current = status_of(&obj);
    if current == Status::Trashed {
        return Ok(TrashResponse {
            id,
            status: Status::Trashed.as_str().to_owned(),
            trashed_at: datetime_field(&obj, "deleted_at"),
        });
    }
    if current.is_publish_state() {
        who.require_publish(author)?;
    }
    let now = state.clock.now_millis();
    let mut patch: FieldMap = HashMap::new();
    patch.insert(
        "status".to_owned(),
        Value::String(Status::Trashed.as_str().to_owned()),
    );
    patch.insert("deleted_at".to_owned(), Value::DateTime(now));
    state
        .store
        .update(&TypeName::from(kind.type_name), ObjectId(id), patch)
        .await?;
    publish_date::disarm(state, kind.type_name, ObjectId(id)).await?;
    Ok(TrashResponse {
        id,
        status: Status::Trashed.as_str().to_owned(),
        trashed_at: Some(now),
    })
}

/// Bring an entry back from the trash as a draft. One that isn't in the trash is a 409.
pub(super) async fn restore(
    state: &AppState,
    who: &AuthedUser,
    kind: Kind,
    id: u64,
) -> Result<TrashResponse, AdminError> {
    // Held so a permanent delete running at the same time sees the entry stay trashed.
    let _writes = publish_date::lock_writes(state).await;
    let (obj, _) = load_authorized(state, who, kind, id).await?;
    if status_of(&obj) != Status::Trashed {
        return Err(AdminError::Conflict(format!(
            "this {} isn't in the trash",
            kind.noun
        )));
    }
    let mut patch: FieldMap = HashMap::new();
    patch.insert(
        "status".to_owned(),
        Value::String(Status::Draft.as_str().to_owned()),
    );
    patch.insert("deleted_at".to_owned(), Value::Null);
    state
        .store
        .update(&TypeName::from(kind.type_name), ObjectId(id), patch)
        .await?;
    Ok(TrashResponse {
        id,
        status: Status::Draft.as_str().to_owned(),
        trashed_at: None,
    })
}

/// Delete a trashed entry for good, retiring its id. One not in the trash is a 409 (trash
/// it first), and so is a page that still has child pages, and an entry anything still
/// links to by id.
pub(super) async fn purge(
    state: &AppState,
    who: &AuthedUser,
    kind: Kind,
    id: u64,
) -> Result<PurgeResponse, AdminError> {
    // Held to the end, as by trash and restore, so the entry stays in the trash from the
    // checks below to the delete.
    let _writes = publish_date::lock_writes(state).await;
    let (obj, author) = load_authorized(state, who, kind, id).await?;
    if status_of(&obj) != Status::Trashed {
        return Err(AdminError::Conflict(format!(
            "move this {} to the trash before deleting it permanently",
            kind.noun
        )));
    }
    if published_at(&obj).is_some() {
        who.require_publish(author)?;
    }
    let linked = refs::references_to(state, kind, id).await?;
    if !linked.is_empty() {
        return Err(AdminError::Conflict(refs::refusal(kind.noun, &linked)));
    }
    // Held so no page can be re-parented under this one between the check and the delete
    // (page saves take the same lock).
    let _hierarchy = if kind.type_name == PAGE_TYPE {
        let held = state.hierarchy_lock.lock().await;
        ensure_childless(state, ObjectId(id)).await?;
        Some(held)
    } else {
        None
    };
    delete_retiring_id(
        state.store.as_ref(),
        &TypeName::from(kind.type_name),
        ObjectId(id),
    )
    .await?;
    Ok(PurgeResponse { id, deleted: true })
}

/// Refuse to delete a page while any page (in any status, the trash included) names it as
/// its parent.
async fn ensure_childless(state: &AppState, id: ObjectId) -> Result<(), AdminError> {
    let n = children_of(state, id).await?.len();
    if n == 0 {
        return Ok(());
    }
    Err(AdminError::Conflict(format!(
        "this page has {n} child page{s}: move {them} to another parent, or delete {them}, first",
        s = if n == 1 { "" } else { "s" },
        them = if n == 1 { "it" } else { "them" },
    )))
}
