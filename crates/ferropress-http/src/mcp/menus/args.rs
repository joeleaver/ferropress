//! The menu tools' arguments, and their conversion into the Menus service's request
//! shapes (the service's own types carry no JSON Schema, which MCP needs).

use rmcp::schemars::{self, JsonSchema};
use serde::Deserialize;

use ferropress_core::LinkTarget;

use crate::admin::menus::{AddItemRequest, MenuItemNode};

/// What a menu item links to. `{"kind":"page","id":12}`, `{"kind":"post","id":40}`,
/// `{"kind":"term","id":3}` or `{"kind":"custom","url":"https://example.com"}`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(super) enum Target {
    /// A page, by its id (from list_pages or list_menu_link_candidates). Its link
    /// follows the page if it moves, and shows in the public menu while the page is
    /// published.
    Page { id: u64 },
    /// A post, by its id (from list_posts or list_menu_link_candidates). Shows while
    /// the post is published.
    Post { id: u64 },
    /// A category or tag (a taxonomy term), by its id from list_menu_link_candidates;
    /// links to the term's archive.
    Term { id: u64 },
    /// Any other link: a path on this site ("/contact"), a full http(s) URL, a
    /// mailto: or tel: link, or a #fragment. Script and data URLs are refused.
    Custom { url: String },
}

impl From<Target> for LinkTarget {
    fn from(t: Target) -> Self {
        match t {
            Target::Page { id } => LinkTarget::Page { id },
            Target::Post { id } => LinkTarget::Post { id },
            Target::Term { id } => LinkTarget::Term { id },
            Target::Custom { url } => LinkTarget::Custom { url },
        }
    }
}

/// `create_menu` arguments.
#[derive(Debug, Deserialize, JsonSchema)]
pub(super) struct CreateMenu {
    /// The menu's name, as the admin shows it ("Main menu").
    pub name: String,
    /// A slug; absent derives one from the name.
    #[serde(default)]
    pub slug: Option<String>,
}

/// `update_menu` arguments: an absent field is left as it is.
#[derive(Debug, Deserialize, JsonSchema)]
pub(super) struct UpdateMenu {
    /// The menu's id (from list_menus).
    pub id: u64,
    /// A new name.
    #[serde(default)]
    pub name: Option<String>,
    /// A new slug.
    #[serde(default)]
    pub slug: Option<String>,
    /// WordPress's "Automatically add new top-level pages to this menu": when true, every
    /// top-level page published from now on is appended to this menu.
    #[serde(default)]
    pub auto_add_pages: Option<bool>,
}

/// One item of the tree `replace_menu_items` sends.
#[derive(Debug, Deserialize, JsonSchema)]
pub(super) struct ItemInput {
    /// The existing item's id, exactly as get_menu returned it; leave it out for a new
    /// item. An item of the menu you leave out of the list is deleted.
    #[serde(default)]
    pub id: Option<u64>,
    /// A handle for this item within this request, unique in the list. Keep the
    /// client_id get_menu returned for an existing item; make one up for a new item
    /// (e.g. "new-1").
    pub client_id: String,
    /// The client_id of the item this one nests under; absent for a top-level item.
    #[serde(default)]
    pub parent_client_id: Option<String>,
    /// The text the menu shows.
    pub label: String,
    /// What it links to.
    pub target: Target,
    /// Open the link in a new tab.
    #[serde(default)]
    pub new_tab: bool,
}

impl From<ItemInput> for MenuItemNode {
    fn from(i: ItemInput) -> Self {
        Self {
            id: i.id,
            client_id: i.client_id,
            parent_client_id: i.parent_client_id,
            label: i.label,
            target: i.target.into(),
            new_tab: i.new_tab,
            resolved: None,
        }
    }
}

/// `replace_menu_items` arguments.
#[derive(Debug, Deserialize, JsonSchema)]
pub(super) struct ReplaceItems {
    /// The menu's id.
    pub id: u64,
    /// The `rev` get_menu returned with the items you edited. If the menu changed since
    /// (someone saved it, or a page was added automatically), nothing is saved and you
    /// get a conflict: read it again and redo your change.
    pub rev: i64,
    /// The menu's whole item tree, in display order: siblings show in the order they
    /// appear in this list.
    pub items: Vec<ItemInput>,
}

/// `add_menu_item` arguments.
#[derive(Debug, Deserialize, JsonSchema)]
pub(super) struct AddMenuItem {
    /// The menu's id (from list_menus). Give this OR `location`.
    #[serde(default)]
    pub menu_id: Option<u64>,
    /// A theme location's key, e.g. "primary" (from list_menu_locations): the item is
    /// added to the menu that location shows. Give this OR `menu_id`.
    #[serde(default)]
    pub location: Option<String>,
    /// What the item links to.
    pub target: Target,
    /// The text the menu shows; absent uses the page's, post's or term's title.
    /// Required for a custom link.
    #[serde(default)]
    pub label: Option<String>,
    /// Open the link in a new tab.
    #[serde(default)]
    pub new_tab: bool,
    /// Nest it under this item (an item id from get_menu); absent: the top level, or
    /// next to the item `after_item_id` / `before_item_id` names.
    #[serde(default)]
    pub parent_item_id: Option<u64>,
    /// Place it right after this item (an item id from get_menu), under the same parent.
    #[serde(default)]
    pub after_item_id: Option<u64>,
    /// Place it right before this item, under the same parent. Neither: it goes last.
    #[serde(default)]
    pub before_item_id: Option<u64>,
}

impl AddMenuItem {
    /// The service request (the menu selector stays with the tool).
    pub(super) fn request(&self) -> AddItemRequest {
        AddItemRequest {
            target: self.target.clone().into(),
            label: self.label.clone(),
            new_tab: self.new_tab,
            parent_item_id: self.parent_item_id,
            after_item_id: self.after_item_id,
            before_item_id: self.before_item_id,
        }
    }
}

/// `list_menu_link_candidates` arguments.
#[derive(Debug, Deserialize, JsonSchema)]
pub(super) struct LinkCandidates {
    /// Keep only targets whose title or URL contains this (case-insensitive).
    #[serde(default)]
    pub q: Option<String>,
    /// The most posts to return (default 50, at most 200). Pages and terms are always
    /// returned in full.
    #[serde(default)]
    pub limit: Option<usize>,
}

/// `assign_menu_location` arguments.
#[derive(Debug, Deserialize, JsonSchema)]
pub(super) struct AssignLocation {
    /// The location's key, e.g. "primary" (from list_menu_locations).
    pub location: String,
    /// The menu to show there (from list_menus). Give this OR `clear`.
    #[serde(default)]
    pub menu_id: Option<u64>,
    /// Show no menu there (the theme's fallback shows instead).
    #[serde(default)]
    pub clear: bool,
}
