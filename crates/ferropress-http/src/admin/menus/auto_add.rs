//! WordPress's "Automatically add new top-level pages to this menu": the hook the page
//! create/publish path calls.

use ferropress_core::LinkTarget;
use ferropress_core::value::{FieldMap, Object, TypeName, Value};
use ferropress_core::{MENU_ITEM_TYPE, MENU_TYPE};

use super::store::{
    menu_auto_add, menu_edge, menu_item_ids, target_from_field, target_to_value, touch_menu,
};
use crate::AppState;
use crate::admin::AdminError;
use crate::fields::i32_field;

/// Append a Page-target [`MenuItem`](ferropress_core::MenuItem) to `menu`'s top level (the auto-add-new-pages hook).
/// IDEMPOTENT: if the menu already targets `page_id` this is a no-op, so a re-publish or
/// re-parent can't add a duplicate. Mirrors `save_items`' create+link discipline — a failed
/// `link` DELETES the just-created orphan (an unlinked `MenuItem` is invisible to
/// `menu_item_ids`, never rendered, and never reclaimed) — and a successful append ends with
/// `touch_menu` so the live `MenuHandle` reloads (a `link` puts no event on the store feed).
/// `item_order` is one past the current max (the next whole-tree save renumbers contiguously).
/// The caller holds `menu_lock`.
async fn append_page_item(
    state: &AppState,
    menu: &Object,
    page_id: u64,
    label: &str,
) -> Result<(), AdminError> {
    let menu_id = menu.id;
    let existing = menu_item_ids(state, menu_id).await?;
    let objs = state
        .store
        .get_many(&TypeName::from(MENU_ITEM_TYPE), &existing)
        .await?;
    // Dup-guard + max `item_order` in a single pass over the current items.
    let mut max_order: Option<i32> = None;
    for o in &objs {
        if let Some(LinkTarget::Page { id }) = target_from_field(o)
            && id == page_id
        {
            return Ok(()); // already present — idempotent
        }
        let order = i32_field(o, "item_order");
        max_order = Some(max_order.map_or(order, |m| m.max(order)));
    }
    let next_order = max_order.map_or(0, |m| m + 1);

    let mut fields = FieldMap::new();
    fields.insert("label".to_owned(), Value::String(label.to_owned()));
    fields.insert("item_order".to_owned(), Value::I32(next_order));
    fields.insert(
        "target".to_owned(),
        target_to_value(&LinkTarget::Page { id: page_id })?,
    );
    fields.insert(
        "meta".to_owned(),
        Value::Json(serde_json::json!({ "new_tab": false })),
    );
    let new_id = state
        .store
        .create(&TypeName::from(MENU_ITEM_TYPE), fields)
        .await?;
    // Link the item to the menu; on failure delete the orphan we just made (as `save_items` does).
    if let Err(e) = state
        .store
        .link(&menu_edge(new_id), menu_id, FieldMap::new())
        .await
    {
        let _ = state
            .store
            .delete(&TypeName::from(MENU_ITEM_TYPE), new_id)
            .await;
        return Err(e.into());
    }
    touch_menu(state, menu).await?;
    Ok(())
}

/// Append a newly-published TOP-LEVEL page to every menu flagged `auto_add_pages` — WordPress's
/// "Automatically add new top-level pages to this menu" behavior. Called SYNCHRONOUSLY from the
/// page create/publish path (NEVER the regen loop), AFTER any `hierarchy_lock` is released: it
/// acquires `menu_lock` itself, so nesting it under `hierarchy_lock` would establish a
/// hierarchy→menu lock ordering the rest of the code deliberately avoids. Best-effort +
/// per-menu isolated: a failure for one menu is logged and neither aborts the page write nor the
/// other menus (a page create/save is `EditOwnContent`; auto-add is a `ManageMenus` convenience
/// that must never fail the author's save).
pub(crate) async fn auto_add_top_level_page(state: &AppState, page_id: u64, title: &str) {
    let _guard = state.menu_lock.lock().await;
    let menus = match state.store.scan(&TypeName::from(MENU_TYPE)).await {
        Ok(m) => m,
        Err(e) => {
            tracing::warn!(page_id, error = %e, "auto-add: scanning menus");
            return;
        }
    };
    for menu in menus {
        if !menu_auto_add(&menu) {
            continue;
        }
        if let Err(e) = append_page_item(state, &menu, page_id, title).await {
            tracing::warn!(page_id, menu_id = menu.id.0, error = ?e, "auto-add: appending page to menu");
        }
    }
}
