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
//! extra fence row, and so does a delete that fails (harmless either way; the next call
//! removes it). Two calls at once each remove only fence rows older than their own, so the
//! newer of their two fences survives.
//!
//! Upstream, rhypedb#115 and #116 propose ids that are never reused; once the store
//! guarantees that, the fence is redundant but still correct.

use std::collections::HashMap;

use crate::ID_FENCE_TYPE;
use crate::error::{CoreError, Result};
use crate::store::RhypeStore;
use crate::value::{FieldMap, ObjectId, TypeName, Value};

/// Delete the object `id` of `type_`, as [`RhypeStore::delete`] does (its `@on_delete`
/// policies apply), and make sure the store never gives `id`, or the id of anything the
/// delete cascades to, to a new object.
pub async fn delete_retiring_id(
    store: &dyn RhypeStore,
    type_: &TypeName,
    id: ObjectId,
) -> Result<()> {
    let fence_type = TypeName::from(ID_FENCE_TYPE);
    let mut fields: FieldMap = HashMap::new();
    fields.insert("retired".to_owned(), Value::U64(id.0));
    let fence = store.create(&fence_type, fields).await?;
    store.delete(type_, id).await?;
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
