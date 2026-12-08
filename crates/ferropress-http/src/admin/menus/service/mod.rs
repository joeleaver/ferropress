//! The Menus service: every operation, rule, capability check and lock behind the
//! admin Menus API, callable by any admin surface (the HTTP handlers in [`super`]
//! today, MCP next) with the caller's [`AuthedUser`]. No transport types: inputs are
//! the plain request shapes re-exported from [`super`] ([`super::SaveItemsRequest`] …), outputs the response DTOs, errors
//! [`AdminError`] (each variant maps to the HTTP status the handlers return).
//!
//! Every operation requires [`Capability::ManageMenus`] (Editor+). Writes run under
//! [`AppState::menu_lock`], which is never combined with any other lock.
//!
//! * Menus: [`list`], [`get_one`], [`create`], [`update`], [`delete`].
//! * The item tree: [`save_items`] (the whole-tree reconcile), [`add_item`] (one item).
//! * The "add item" picker: [`link_candidates`].
//! * Theme locations: [`fn@locations`], [`fn@assign_location`].

mod add_item;
mod candidates;
mod items;
mod locations;

use ferropress_core::MENU_TYPE;
use ferropress_core::id_fence::delete_retiring_id;
use ferropress_core::role::Capability;
use ferropress_core::value::{FieldMap, ObjectId, TypeName, Value};

use super::display::load_menu_detail;
use super::model::{CreateMenuRequest, MenuDetail, MenuRef, MenuSummary, UpdateMenuRequest};
use super::store::{menu_slug_taken, resolve_slug};
use crate::AppState;
use crate::admin::{AdminError, AuthedUser, content_ops};
use crate::fields::str_field;

pub use add_item::add_item;
pub use candidates::{LINK_CANDIDATE_DEFAULT_LIMIT, LINK_CANDIDATE_MAX_LIMIT, link_candidates};
pub use items::save_items;
pub use locations::{assign_location, locations};

/// Every menu (`GET /admin/api/menus`) with its item count, name-sorted.
pub async fn list(state: &AppState, who: &AuthedUser) -> Result<Vec<MenuSummary>, AdminError> {
    who.require(Capability::ManageMenus)?;

    let menus = state.store.scan(&TypeName::from(MENU_TYPE)).await?;
    // One batched traversal for every menu's item count (not a get_links per menu).
    let ids: Vec<ObjectId> = menus.iter().map(|m| m.id).collect();
    let items_per = state
        .store
        .get_links_many(&TypeName::from(MENU_TYPE), &ids, "items")
        .await?;
    let mut out: Vec<MenuSummary> = menus
        .iter()
        .zip(items_per)
        .map(|(m, item_ids)| MenuSummary {
            id: m.id.0,
            slug: str_field(m, "slug").unwrap_or_default(),
            name: str_field(m, "name").unwrap_or_default(),
            item_count: item_ids.len(),
        })
        .collect();
    out.sort_by(|a, b| a.name.cmp(&b.name).then(a.id.cmp(&b.id)));
    Ok(out)
}

/// One menu (`GET /admin/api/menus/{id}`) + its item forest, ready to edit.
pub async fn get_one(
    state: &AppState,
    who: &AuthedUser,
    id: u64,
) -> Result<MenuDetail, AdminError> {
    who.require(Capability::ManageMenus)?;
    load_menu_detail(state, id).await
}

/// Create a menu (`POST /admin/api/menus`) (empty; items are added via the item PUT).
pub async fn create(
    state: &AppState,
    who: &AuthedUser,
    body: &CreateMenuRequest,
) -> Result<MenuRef, AdminError> {
    who.require(Capability::ManageMenus)?;

    let name = body.name.trim().to_owned();
    if name.is_empty() {
        return Err(AdminError::BadRequest("a menu needs a name".to_owned()));
    }
    let slug = resolve_slug(body.slug.as_deref(), &name)?;

    // Serialize the uniqueness pre-check + create so two creates can't both pass it.
    let _guard = state.menu_lock.lock().await;
    if menu_slug_taken(state, &slug, None).await? {
        return Err(AdminError::Conflict(format!(
            "a menu with the slug {slug:?} already exists"
        )));
    }

    let mut fields: FieldMap = FieldMap::new();
    fields.insert("slug".to_owned(), Value::String(slug.clone()));
    fields.insert("name".to_owned(), Value::String(name.clone()));
    fields.insert("meta".to_owned(), Value::Json(serde_json::json!({})));
    let id = state
        .store
        .create(&TypeName::from(MENU_TYPE), fields)
        .await?;

    Ok(MenuRef {
        id: id.0,
        slug,
        name,
    })
}

/// Rename a menu (`PUT /admin/api/menus/{id}`), optionally re-slug it, and set its
/// auto-add flag. An absent name keeps the current one, read under the lock, so an edit
/// that only changes the flag can't undo a concurrent rename.
pub async fn update(
    state: &AppState,
    who: &AuthedUser,
    id: u64,
    body: &UpdateMenuRequest,
) -> Result<MenuRef, AdminError> {
    who.require(Capability::ManageMenus)?;

    let given_name = body.name.as_deref().map(str::trim);
    if given_name.is_some_and(str::is_empty) {
        return Err(AdminError::BadRequest("a menu needs a name".to_owned()));
    }

    let _guard = state.menu_lock.lock().await;
    let current = state
        .store
        .get(&TypeName::from(MENU_TYPE), ObjectId(id))
        .await?;
    let name = match given_name {
        Some(name) => name.to_owned(),
        None => str_field(&current, "name").unwrap_or_default(),
    };
    let slug = match body
        .slug
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(s) => content_ops::validate_slug(s)?,
        None => str_field(&current, "slug").unwrap_or_default(),
    };
    if menu_slug_taken(state, &slug, Some(ObjectId(id))).await? {
        return Err(AdminError::Conflict(format!(
            "a menu with the slug {slug:?} already exists"
        )));
    }

    let mut patch: FieldMap = FieldMap::new();
    patch.insert("slug".to_owned(), Value::String(slug.clone()));
    patch.insert("name".to_owned(), Value::String(name.clone()));
    // Persist the auto-add flag when the request carries it. `meta` is one Value::Json field and
    // `store.update` patches at field granularity, so read-modify-write the CURRENT meta (like
    // `touch_menu`) — writing it from scratch would destroy `_rev` and any other keys.
    if let Some(flag) = body.auto_add_pages {
        let mut meta = match current.get("meta") {
            Some(Value::Json(j)) if j.is_object() => j.clone(),
            _ => serde_json::json!({}),
        };
        meta.as_object_mut()
            .expect("meta is an object by construction above")
            .insert("auto_add_pages".to_owned(), serde_json::Value::Bool(flag));
        patch.insert("meta".to_owned(), Value::Json(meta));
    }
    state
        .store
        .update(&TypeName::from(MENU_TYPE), ObjectId(id), patch)
        .await?;

    Ok(MenuRef { id, slug, name })
}

/// Delete a menu (`DELETE /admin/api/menus/{id}`); the SDL cascade removes its items
/// (and their descendants) and any [`MenuLocation`](ferropress_core::MenuLocation)
/// assignment pointing at it.
pub async fn delete(state: &AppState, who: &AuthedUser, id: u64) -> Result<(), AdminError> {
    who.require(Capability::ManageMenus)?;
    // Under menu_lock so the SDL cascade (menu → its items) can't race a concurrent
    // whole-tree save into orphaned MenuItems — save_items holds the same lock and
    // re-checks the menu's existence under it.
    let _guard = state.menu_lock.lock().await;
    // NotFound (404, not 204) for a menu that never existed.
    state
        .store
        .get(&TypeName::from(MENU_TYPE), ObjectId(id))
        .await?;
    // Retired with its cascaded items, never reused (`ferropress_core::id_fence`).
    delete_retiring_id(
        state.store.as_ref(),
        &TypeName::from(MENU_TYPE),
        ObjectId(id),
    )
    .await?;
    Ok(())
}
