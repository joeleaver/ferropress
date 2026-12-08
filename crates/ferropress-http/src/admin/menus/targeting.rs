//! Which menu items link to a given target: the menus' part of the guard a permanent
//! delete of a post or page runs (see `admin::trash::refs`).

use std::collections::HashMap;

use ferropress_core::value::{ObjectId, TypeName};
use ferropress_core::{LinkTarget, MENU_ITEM_TYPE, MENU_TYPE};

use super::store::{menu_edge, target_from_field};
use crate::AppState;
use crate::admin::AdminError;
use crate::fields::str_field;

/// One menu item linking to the target.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct TargetingItem {
    /// The name of the menu the item is in (empty for an item linked to no menu).
    pub menu: String,
    /// The item's own label (empty when it shows the target's title).
    pub label: String,
}

/// Every menu item, in every menu, whose target is `target`, ordered by menu then label.
/// An item belonging to no menu is included too: it is never shown, but its stored target
/// would still point at whatever object takes the id next.
pub(crate) async fn items_targeting(
    state: &AppState,
    target: &LinkTarget,
) -> Result<Vec<TargetingItem>, AdminError> {
    let items = state.store.scan(&TypeName::from(MENU_ITEM_TYPE)).await?;
    let mut names: HashMap<ObjectId, String> = HashMap::new();
    let mut out = Vec::new();
    for item in items
        .iter()
        .filter(|o| target_from_field(o).as_ref() == Some(target))
    {
        let menu = match state.store.get_links(&menu_edge(item.id)).await?.first() {
            Some(&(menu_id, _)) => menu_name(state, &mut names, menu_id).await?,
            None => String::new(),
        };
        out.push(TargetingItem {
            menu,
            label: str_field(item, "label").unwrap_or_default(),
        });
    }
    out.sort();
    Ok(out)
}

/// A menu's display name (its slug when it has no name), looked up once per menu.
async fn menu_name(
    state: &AppState,
    names: &mut HashMap<ObjectId, String>,
    id: ObjectId,
) -> Result<String, AdminError> {
    if let Some(name) = names.get(&id) {
        return Ok(name.clone());
    }
    let menu = state.store.get(&TypeName::from(MENU_TYPE), id).await?;
    let name = str_field(&menu, "name")
        .filter(|n| !n.trim().is_empty())
        .or_else(|| str_field(&menu, "slug"))
        .unwrap_or_default();
    names.insert(id, name.clone());
    Ok(name)
}
