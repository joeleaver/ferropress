//! The whole-tree item PUT: reconcile a menu's item forest to the full desired state.

use std::collections::{HashMap, HashSet};

use ferropress_core::error::CoreError;
use ferropress_core::role::Capability;
use ferropress_core::value::{FieldMap, Object, ObjectId, TypeName, Value};
use ferropress_core::{MENU_ITEM_TYPE, MENU_TYPE};

use super::super::display::load_menu_detail;
use super::super::forest::{sibling_ordinals, topo_order, validate_forest};
use super::super::model::{MenuDetail, MenuItemNode, SaveItemsRequest};
use super::super::store::{
    internal, item_parent_edge, menu_edge, menu_item_ids, menu_rev, target_to_value, touch_menu,
};
use crate::AppState;
use crate::admin::{AdminError, AuthedUser, reconcile_to_one};

/// Reconcile the menu's item tree to the FULL desired forest in the body
/// (`PUT /admin/api/menus/{id}/items`), returning the reconciled menu. See the
/// [`menus`](crate::admin::menus) module docs for the reconcile contract. The body must
/// carry the `rev` the forest was edited from (a 400 on the `rev` field otherwise): a
/// whole-tree replace without it would silently delete whatever was added since the
/// caller read the menu. When the menu has changed since that revision, nothing is
/// written and the save is a [`AdminError::Conflict`] on the `rev` field.
pub async fn save_items(
    state: &AppState,
    who: &AuthedUser,
    id: u64,
    body: &SaveItemsRequest,
) -> Result<MenuDetail, AdminError> {
    who.require(Capability::ManageMenus)?;

    let Some(expected) = body.rev else {
        return Err(AdminError::BadRequest(
            "send the menu's `rev` (from reading the menu) with its items, so a change made \
             since you read it isn't overwritten"
                .to_owned(),
        )
        .on_field("rev"));
    };

    // Validate the whole forest in memory BEFORE any lock/write (all-or-nothing intent).
    validate_forest(&body.items)?;

    let _guard = state.menu_lock.lock().await;

    // Existence check UNDER the lock (404 otherwise), serialized against delete() so
    // this can't link items into a menu being concurrently removed. Keep the object so we
    // can bump its `meta._rev` at the end (see `touch_menu`).
    let menu = state
        .store
        .get(&TypeName::from(MENU_TYPE), ObjectId(id))
        .await?;

    // The optimistic-concurrency check, under the same lock every tree change takes, so
    // nothing can change the menu between this comparison and the writes below.
    let current = menu_rev(&menu);
    if expected != current {
        return Err(AdminError::Conflict(format!(
            "the menu changed since you read it (you sent rev {expected}, it is now at rev \
             {current}); read it again and reapply your change"
        ))
        .on_field("rev"));
    }

    reconcile_locked(state, &menu, &body.items).await
}

/// The reconcile itself: make `menu`'s items exactly the forest `items`, then return the
/// menu as stored. The caller holds [`menu_lock`](crate::AppState::menu_lock), has run
/// [`validate_forest`] on `items`, and read `menu` under that lock.
pub(super) async fn reconcile_locked(
    state: &AppState,
    menu: &Object,
    items: &[MenuItemNode],
) -> Result<MenuDetail, AdminError> {
    let id = menu.id.0;

    // The menu's current items — the deletion baseline + the ownership allow-list.
    let existing = menu_item_ids(state, ObjectId(id)).await?;
    let existing_set: HashSet<u64> = existing.iter().map(|o| o.0).collect();

    // Every node that claims an id must claim one of THIS menu's items (no adopting
    // another menu's item, no resurrecting a stale id), and no id twice.
    let mut claimed: HashSet<u64> = HashSet::new();
    for n in items {
        if let Some(nid) = n.id {
            if !existing_set.contains(&nid) {
                return Err(AdminError::BadRequest(format!(
                    "menu item {nid} does not belong to this menu"
                )));
            }
            if !claimed.insert(nid) {
                return Err(AdminError::BadRequest(format!(
                    "menu item {nid} is listed twice"
                )));
            }
        }
    }

    let ordered = topo_order(items)?;
    let ordinals = sibling_ordinals(items);

    // Reconcile order is UPSERT-then-DELETE, deliberately. rhypedb has no multi-object
    // transaction, so a fault partway through can't be rolled back; upserting first
    // means a partial failure leaves a SUPERSET of the desired items (extra rows a
    // re-submit of this idempotent desired-state PUT reconciles away) rather than a
    // subset (lost items). Deleting removed items only AFTER every kept child has been
    // repointed also means a removed parent's cascade can never take a surviving child.
    // Upsert every desired node parents-first, mapping client_id -> ObjectId so a new
    // child resolves its (possibly new) parent. Kept ids accumulate for the delete pass.
    let mut resolved: HashMap<&str, ObjectId> = HashMap::new();
    let mut kept: HashSet<u64> = HashSet::new();
    for n in &ordered {
        let parent_oid: Option<ObjectId> = match n.parent_client_id.as_deref() {
            Some(pc) => Some(*resolved.get(pc).ok_or_else(|| {
                internal("topological order violated: a child preceded its parent")
            })?),
            None => None,
        };
        let order = ordinals.get(n.client_id.as_str()).copied().unwrap_or(0);
        let target_val = target_to_value(&n.target)?;
        let meta_val = Value::Json(serde_json::json!({ "new_tab": n.new_tab }));

        let oid = match n.id {
            Some(nid) => {
                let mut patch: FieldMap = FieldMap::new();
                patch.insert("label".to_owned(), Value::String(n.label.clone()));
                patch.insert("item_order".to_owned(), Value::I32(order));
                patch.insert("target".to_owned(), target_val);
                patch.insert("meta".to_owned(), meta_val);
                state
                    .store
                    .update(&TypeName::from(MENU_ITEM_TYPE), ObjectId(nid), patch)
                    .await?;
                reconcile_to_one(&state.store, &item_parent_edge(ObjectId(nid)), parent_oid)
                    .await?;
                kept.insert(nid);
                ObjectId(nid)
            }
            None => {
                let mut fields: FieldMap = FieldMap::new();
                fields.insert("label".to_owned(), Value::String(n.label.clone()));
                fields.insert("item_order".to_owned(), Value::I32(order));
                fields.insert("target".to_owned(), target_val);
                fields.insert("meta".to_owned(), meta_val);
                let new_id = state
                    .store
                    .create(&TypeName::from(MENU_ITEM_TYPE), fields)
                    .await?;
                // Link the menu; on failure delete the orphan we just made.
                if let Err(e) = state
                    .store
                    .link(&menu_edge(new_id), ObjectId(id), FieldMap::new())
                    .await
                {
                    let _ = state
                        .store
                        .delete(&TypeName::from(MENU_ITEM_TYPE), new_id)
                        .await;
                    return Err(e.into());
                }
                if let Some(p) = parent_oid
                    && let Err(e) = state
                        .store
                        .link(&item_parent_edge(new_id), p, FieldMap::new())
                        .await
                {
                    let _ = state
                        .store
                        .delete(&TypeName::from(MENU_ITEM_TYPE), new_id)
                        .await;
                    return Err(e.into());
                }
                new_id
            }
        };
        resolved.insert(n.client_id.as_str(), oid);
    }

    // Delete every existing item the desired forest dropped. A cascade (deleting a
    // removed parent) may have already taken some, so a NotFound is tolerated.
    for old in existing {
        if !kept.contains(&old.0) {
            match state
                .store
                .delete(&TypeName::from(MENU_ITEM_TYPE), old)
                .await
            {
                Ok(()) => {}
                Err(CoreError::NotFound { .. }) => {}
                Err(e) => return Err(e.into()),
            }
        }
    }

    // Bump the menu's `meta._rev` LAST — a reliable `Menu` Update ChangeEvent that fires
    // AFTER every (eventless) item `link`/`unlink` above has committed. Link/unlink
    // put no event on the store feed, so the serve regen loop's menu reload keys off object create/
    // update/delete events; the individual item creates fire BEFORE their `link` to this menu
    // commits, so a reload racing those creates could observe a partial forest with no trailing
    // event to correct it. This touch guarantees a final event once the tree is fully linked,
    // so the live `MenuHandle` always converges on the settled state.
    touch_menu(state, menu).await?;

    // Return the reconciled menu (identity + freshly-numbered item forest + resolved
    // display) as the AUTHORITATIVE save result: the client re-seeds its editor from
    // THIS response — every just-created item now carries its real id — so there is no
    // second, fallible GET whose failure could leave `id: None` rows a later save would
    // duplicate. `resolved` is dropped from the map by the `save_items` reconcile above;
    // rebuild the full detail (this also settles the just-bumped `_rev`).
    load_menu_detail(state, id).await
}
