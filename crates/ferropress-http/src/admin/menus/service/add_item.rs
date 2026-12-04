//! Adding ONE item to a menu: the "add to menu" convenience over the whole-tree reconcile.
//!
//! The menu's current forest is read, the new item is placed in it, and the result goes
//! through the same validation and reconcile a whole-tree save does — all under
//! [`menu_lock`](crate::AppState::menu_lock), so nothing can change the menu in between
//! and no revision round-trip is needed.

use std::collections::HashSet;

use ferropress_core::LinkTarget;
use ferropress_core::error::CoreError;
use ferropress_core::role::Capability;
use ferropress_core::status::Status;
use ferropress_core::value::{ObjectId, TypeName};
use ferropress_core::{MENU_TYPE, PAGE_TYPE, POST_TYPE, TERM_TYPE};

use super::super::display::load_menu_detail;
use super::super::forest::validate_forest;
use super::super::model::{AddItemRequest, AddItemResponse, MenuItemNode};
use super::items::reconcile_locked;
use crate::AppState;
use crate::admin::{AdminError, AuthedUser};
use crate::fields::str_field;

/// The `client_id` the new item takes in the forest handed to the reconcile. Existing
/// items' client ids are their numeric ids, so this can't collide with one.
const NEW_CLIENT_ID: &str = "new";

/// Add one item to menu `id` (see [`AddItemRequest`] for where it goes), answering the new
/// item's id and the menu after the change. The target must exist (a page or post in any
/// status but trashed — it shows in the public nav once published — or a term); a
/// missing or trashed one is refused rather than added as a dead item.
pub async fn add_item(
    state: &AppState,
    who: &AuthedUser,
    id: u64,
    body: &AddItemRequest,
) -> Result<AddItemResponse, AdminError> {
    who.require(Capability::ManageMenus)?;
    if body.after_item_id.is_some() && body.before_item_id.is_some() {
        return Err(AdminError::BadRequest(
            "give after_item_id OR before_item_id, not both".to_owned(),
        )
        .on_field("after_item_id"));
    }

    let _guard = state.menu_lock.lock().await;
    let menu = state
        .store
        .get(&TypeName::from(MENU_TYPE), ObjectId(id))
        .await?;
    let label = item_label(state, body).await?;

    let current = load_menu_detail(state, id).await?;
    let before: HashSet<u64> = current.items.iter().filter_map(|n| n.id).collect();
    let mut items: Vec<MenuItemNode> = current
        .items
        .into_iter()
        .map(|n| MenuItemNode {
            resolved: None,
            ..n
        })
        .collect();
    let (parent, at) = placement(&items, body)?;
    items.insert(
        at,
        MenuItemNode {
            id: None,
            client_id: NEW_CLIENT_ID.to_owned(),
            parent_client_id: parent,
            label,
            target: body.target.clone(),
            new_tab: body.new_tab,
            resolved: None,
        },
    );
    validate_forest(&items)?;

    let menu = reconcile_locked(state, &menu, &items).await?;
    let item_id = menu
        .items
        .iter()
        .filter_map(|n| n.id)
        .find(|i| !before.contains(i))
        .ok_or_else(|| {
            super::super::store::internal("the added menu item is missing after the save")
        })?;
    Ok(AddItemResponse { item_id, menu })
}

/// Where the new item goes: its parent's client id and its index in the flat forest.
/// Siblings are ordered by their position in that list, so inserting right after (or
/// before) a sibling places it next to that sibling, and appending puts it last.
fn placement(
    items: &[MenuItemNode],
    body: &AddItemRequest,
) -> Result<(Option<String>, usize), AdminError> {
    let index_of = |item: u64, field: &'static str| {
        items
            .iter()
            .position(|n| n.id == Some(item))
            .ok_or_else(|| {
                AdminError::BadRequest(format!("menu item {item} is not in this menu"))
                    .on_field(field)
            })
    };
    let parent = match body.parent_item_id {
        Some(p) => {
            index_of(p, "parent_item_id")?;
            Some(p.to_string())
        }
        None => None,
    };
    let sibling = match (body.after_item_id, body.before_item_id) {
        (Some(after), _) => Some((index_of(after, "after_item_id")?, 1, "after_item_id")),
        (None, Some(before)) => Some((index_of(before, "before_item_id")?, 0, "before_item_id")),
        (None, None) => None,
    };
    match sibling {
        None => Ok((parent, items.len())),
        Some((at, offset, field)) => {
            let sibling_parent = items[at].parent_client_id.clone();
            if let Some(p) = body.parent_item_id
                && sibling_parent != parent
            {
                return Err(AdminError::BadRequest(format!(
                    "menu item {} is not a child of menu item {p}",
                    items[at].client_id
                ))
                .on_field(field));
            }
            Ok((sibling_parent, at + offset))
        }
    }
}

/// The new item's label: the one given, or the target's own title (a term's name). Also
/// the check that the target exists in the store (not a cached snapshot, which lags a
/// just-created term) and isn't in the trash, where it could never show.
async fn item_label(state: &AppState, body: &AddItemRequest) -> Result<String, AdminError> {
    let given = body
        .label
        .as_deref()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(str::to_owned);
    let (what, type_name, title_field, id) = match &body.target {
        LinkTarget::Page { id } => ("page", PAGE_TYPE, "title", *id),
        LinkTarget::Post { id } => ("post", POST_TYPE, "title", *id),
        LinkTarget::Term { id } => ("term", TERM_TYPE, "name", *id),
        LinkTarget::Custom { .. } => {
            return given.ok_or_else(|| {
                AdminError::BadRequest("a custom link needs a label".to_owned()).on_field("label")
            });
        }
    };
    let target = match state
        .store
        .get(&TypeName::from(type_name), ObjectId(id))
        .await
    {
        Ok(obj) => obj,
        Err(CoreError::NotFound { .. }) => {
            return Err(
                AdminError::BadRequest(format!("there is no {what} with id {id}"))
                    .on_field("target"),
            );
        }
        Err(e) => return Err(e.into()),
    };
    if str_field(&target, "status").as_deref() == Some(Status::Trashed.as_str()) {
        return Err(AdminError::BadRequest(format!(
            "{what} {id} is in the trash; restore it before linking to it"
        ))
        .on_field("target"));
    }
    Ok(given.unwrap_or_else(|| str_field(&target, title_field).unwrap_or_default()))
}
