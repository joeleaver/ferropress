//! Deleting an object so that its id is never handed out again.
//!
//! ## The hazard
//!
//! The store gives every new object, of any type, the next number from one counter, and
//! when it opens it starts that counter at one past the highest id it still holds. So once
//! the newest object is deleted and the store reopens, the next object created gets the
//! deleted one's id. Anything that kept that id as plain data (a menu item's target, the
//! homepage setting, a widget's or a plugin's settings, an id an MCP client or an open
//! admin tab remembers) then silently names the new, unrelated object: a purged "About"
//! that was the homepage would make the next page created the homepage.
//!
//! ## The fence
//!
//! [`delete_retiring_id`] first creates an [`ID_FENCE_TYPE`] row. It takes an id from the
//! same counter, so its id is higher than every object that exists at that moment,
//! including the one being deleted and everything its delete cascades to (a post's comments
//! and revisions). Then it deletes the object, then the older fence rows. One fence row
//! always survives, with the highest id ever fenced, so the counter can never restart at or
//! below an id deleted this way: such an id stays missing for good, across restarts, and a
//! reference to it resolves to nothing rather than to whatever comes next.
//!
//! The fence holds by construction, whatever writes references later: a reference stored
//! after the delete (a stale menu editor, a cached id sent by an agent) still names a gone
//! id, never a new object. No reader sees a fence row, because it is its own type.
//!
//! The steps need no lock and no transaction. A crash after the fence is created leaves an
//! extra fence row, and so does a delete that fails, or a failure to remove the older
//! fence rows after the delete (harmless each time; the next call removes them). Two
//! calls at once each remove only fence rows older than their own, so the newer of their
//! two fences survives.
//!
//! ## Which deletes go through it
//!
//! Every hard delete of a row whose id leaves the server (in an API answer, an MCP reply,
//! a form, a cookie) or is kept as plain data in another row: posts and pages (the purge,
//! and the rollback of a create that failed half way), media, terms, menus and their
//! items, users (a session cookie names its user by id, so a reused id would let a deleted
//! user's cookie in as whoever got the id), comments, widgets, redirects and API tokens.
//! A rollback is fenced too: the row was visible, to a list or the change feed, for as long
//! as it existed.
//!
//! The rows deleted the plain way are those nothing names by id: `Setting` and
//! `MenuLocation` rows (found by their unique key, and no answer carries their id), the
//! `MediaUsage` index rows (found by their `holder` key; [`crate::media_usage`]), fence
//! rows themselves, and the stored-theme rows. A `ThemeDraft` is deleted only in the same
//! transaction that creates a `ThemeChange` audit row (a discard) or a `ThemeRevision` and
//! its audit rows (a publish); audit rows are never deleted, so a row with a higher id
//! always outlives the draft, and the counter can never come back down to its id.
//!
//! Upstream, rhypedb#115 and #116 propose ids that are never reused; once the store
//! guarantees that, the fence is redundant but still correct.

use std::collections::HashMap;

use crate::ID_FENCE_TYPE;
use crate::error::{CoreError, Result};
use crate::store::RhypeStore;
use crate::txn::{Guard, Transaction};
use crate::value::{FieldMap, ObjectId, TypeName, Value};

/// Delete the object `id` of `type_`, as [`RhypeStore::delete`] does (its `@on_delete`
/// policies apply), and make sure the store never gives `id`, or the id of anything the
/// delete cascades to, to a new object.
///
/// A delete the store refuses (`NotFound`, an `@on_delete(deny)` link still in place)
/// answers the store's error unchanged, and leaves an extra fence row (module docs).
pub async fn delete_retiring_id(
    store: &dyn RhypeStore,
    type_: &TypeName,
    id: ObjectId,
) -> Result<()> {
    let fence = raise(store, id).await?;
    store.delete(type_, id).await?;
    settle(store, fence).await;
    Ok(())
}

/// [`delete_retiring_id`], but only while `guard` holds on the object: the delete runs as
/// a guarded transaction, so a write that changed the object since the caller read it
/// fails the delete with a guard conflict, and nothing is deleted.
pub async fn delete_retiring_id_if(
    store: &dyn RhypeStore,
    type_: &TypeName,
    id: ObjectId,
    guard: Guard,
) -> Result<()> {
    let fence = raise(store, id).await?;
    let mut txn = Transaction::new();
    txn.delete_if(type_.clone(), id, guard);
    store.transaction(txn).await?;
    settle(store, fence).await;
    Ok(())
}

/// Delete each of `ids` of `type_` behind one fence, so that none of them, nor anything
/// their deletes cascade to, is ever given to a new object. An id that is already gone is
/// skipped, so the list may name objects an earlier delete in it cascaded to (a menu item
/// and its children). Stops at the first other error, as [`delete_retiring_id`] does.
pub async fn delete_all_retiring_ids(
    store: &dyn RhypeStore,
    type_: &TypeName,
    ids: &[ObjectId],
) -> Result<()> {
    let Some(highest) = ids.iter().copied().max_by_key(|id| id.0) else {
        return Ok(());
    };
    let fence = raise(store, highest).await?;
    for id in ids {
        match store.delete(type_, *id).await {
            Ok(()) | Err(CoreError::NotFound { .. }) => {}
            Err(e) => return Err(e),
        }
    }
    settle(store, fence).await;
    Ok(())
}

/// Create a fence row. Its id comes from the store's one counter, so it is above every id
/// that exists now. `retired` is recorded on it for whoever reads the store by hand.
async fn raise(store: &dyn RhypeStore, retired: ObjectId) -> Result<ObjectId> {
    let mut fields: FieldMap = HashMap::new();
    fields.insert("retired".to_owned(), Value::U64(retired.0));
    store.create(&TypeName::from(ID_FENCE_TYPE), fields).await
}

/// Remove the fence rows older than `fence`, which stands above all of them. By now the
/// delete has happened, so a failure here is logged rather than answered: the caller's
/// delete succeeded, the fence holds, and the rows left over are harmless (the next call
/// removes them). Answering it would report a delete that happened as failed, and make a
/// caller skip what follows a delete (media's bytes).
async fn settle(store: &dyn RhypeStore, fence: ObjectId) {
    if let Err(e) = remove_older_fences(store, fence).await {
        tracing::warn!(error = %e, fence = fence.0, "old id fence rows were not removed; the next delete retries");
    }
}

async fn remove_older_fences(store: &dyn RhypeStore, fence: ObjectId) -> Result<()> {
    let fence_type = TypeName::from(ID_FENCE_TYPE);
    for old in store.scan(&fence_type).await? {
        if old.id.0 >= fence.0 {
            continue;
        }
        match store.delete(&fence_type, old.id).await {
            // Another call removed it first: it had a newer fence of its own.
            Ok(()) | Err(CoreError::NotFound { .. }) => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}
