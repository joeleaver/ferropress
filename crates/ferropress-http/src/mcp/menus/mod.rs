//! Navigation-menu tools. Each one calls [`crate::admin::menus::service`], the code the
//! admin's Menus screen runs, as the token's user (managing menus needs the
//! `ManageMenus` capability: Editor and up). A menu is a named tree of links; which menu
//! a theme location (the header's "primary", say) shows is a separate assignment.

mod args;

use axum::http::request::Parts;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::CallToolResult;
use rmcp::{ErrorData, handler::server::tool::Extension, tool, tool_router};
use serde_json::json;

use crate::AppState;
use crate::admin::menus::{
    AddItemResponse, AssignLocationRequest, CreateMenuRequest, LinkCandidateQuery,
    SaveItemsRequest, UpdateMenuRequest, service,
};
use crate::admin::{AdminError, AuthedUser};

use super::FerropressMcp;
use super::edit::{ById, both};
use super::reply::{caller, reply};
use args::{AddMenuItem, AssignLocation, CreateMenu, LinkCandidates, ReplaceItems, UpdateMenu};

#[tool_router(router = menus_router, vis = "pub(super)")]
impl FerropressMcp {
    #[tool(
        description = "List the navigation menus: id, name, slug and how many items each holds. Which menu a theme location shows is in list_menu_locations.",
        annotations(read_only_hint = true)
    )]
    async fn list_menus(
        &self,
        Extension(parts): Extension<Parts>,
    ) -> Result<CallToolResult, ErrorData> {
        let who = caller(&parts)?;
        reply(
            service::list(&self.state, &who)
                .await
                .map(|menus| json!({ "menus": menus })),
        )
    }

    #[tool(
        description = "Get one menu: name, slug, auto_add_pages, its revision `rev`, and its items as a flat list in display order. Each item has its `id`, a `client_id` (its id as a string) and `parent_client_id` (its parent item's client_id; absent at the top level), a `label`, a `target` ({\"kind\":\"page\"|\"post\"|\"term\",\"id\":…} or {\"kind\":\"custom\",\"url\":…}) and `resolved` (the target's title, and its `href` when it shows on the public site; no href means a draft or deleted target the public menu skips).",
        annotations(read_only_hint = true)
    )]
    async fn get_menu(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(ById { id }): Parameters<ById>,
    ) -> Result<CallToolResult, ErrorData> {
        let who = caller(&parts)?;
        reply(service::get_one(&self.state, &who, id).await)
    }

    #[tool(
        description = "Create an empty menu. Add items with add_menu_item, and show it in a theme location with assign_menu_location. Answers its id, slug and name."
    )]
    async fn create_menu(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(CreateMenu { name, slug }): Parameters<CreateMenu>,
    ) -> Result<CallToolResult, ErrorData> {
        let who = caller(&parts)?;
        reply(service::create(&self.state, &who, &CreateMenuRequest { name, slug }).await)
    }

    #[tool(
        description = "Rename or re-slug a menu, or turn its auto_add_pages setting on or off (when on, each new top-level page is appended to the menu as it's published). Only the fields you give change."
    )]
    async fn update_menu(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(args): Parameters<UpdateMenu>,
    ) -> Result<CallToolResult, ErrorData> {
        let who = caller(&parts)?;
        reply(update(&self.state, &who, args).await)
    }

    #[tool(
        description = "Delete a menu and all its items; any theme location showing it shows no menu afterwards.",
        annotations(destructive_hint = true)
    )]
    async fn delete_menu(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(ById { id }): Parameters<ById>,
    ) -> Result<CallToolResult, ErrorData> {
        let who = caller(&parts)?;
        reply(
            service::delete(&self.state, &who, id)
                .await
                .map(|()| json!({ "deleted": id })),
        )
    }

    #[tool(
        description = "Add one link to a menu, chosen by `menu_id` or by theme `location` (e.g. \"primary\", the site header). The target is a page, post or term by id, or a custom URL; the label defaults to the target's title. It goes last at the top level unless you nest it (`parent_item_id`) or place it next to an item (`after_item_id` / `before_item_id`; item ids come from get_menu). The public site shows the change at once. Answers the new `item_id` and the whole menu."
    )]
    async fn add_menu_item(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(args): Parameters<AddMenuItem>,
    ) -> Result<CallToolResult, ErrorData> {
        let who = caller(&parts)?;
        reply(add_item(&self.state, &who, args).await)
    }

    #[tool(
        description = "Replace a menu's whole item tree: to reorder, relabel, nest, or remove items. Start from get_menu: send its items back with your changes (keep each existing item's id and client_id; give new items no id and a new client_id) plus the `rev` it returned. Items you leave out are deleted. Refused with a conflict if the menu changed since your read. Answers the menu as saved."
    )]
    async fn replace_menu_items(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(ReplaceItems { id, rev, items }): Parameters<ReplaceItems>,
    ) -> Result<CallToolResult, ErrorData> {
        let who = caller(&parts)?;
        let request = SaveItemsRequest {
            items: items.into_iter().map(Into::into).collect(),
            rev: Some(rev),
        };
        reply(service::save_items(&self.state, &who, id, &request).await)
    }

    #[tool(
        description = "What a menu item can link to: published pages and posts, and categories/tags (terms), each with kind, id, title and the URL it links to (terms also carry their taxonomy and depth). Pages and terms come in full; posts are capped by `limit` (posts_truncated says when more matched; narrow with `q`).",
        annotations(read_only_hint = true)
    )]
    async fn list_menu_link_candidates(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(LinkCandidates { q, limit }): Parameters<LinkCandidates>,
    ) -> Result<CallToolResult, ErrorData> {
        let who = caller(&parts)?;
        let query = LinkCandidateQuery { q, limit };
        reply(service::link_candidates(&self.state, &who, &query).await)
    }

    #[tool(
        description = "List the places the active theme shows a menu (e.g. \"primary\", the site header): each location's key, label, and the menu assigned to it (null for none). A location with declared: false is left over from another theme; it can only be cleared.",
        annotations(read_only_hint = true)
    )]
    async fn list_menu_locations(
        &self,
        Extension(parts): Extension<Parts>,
    ) -> Result<CallToolResult, ErrorData> {
        let who = caller(&parts)?;
        reply(
            service::locations(&self.state, &who)
                .await
                .map(|locations| json!({ "locations": locations })),
        )
    }

    #[tool(
        description = "Show a menu in a theme location (replacing whatever it showed), or `clear` the location. Location keys come from list_menu_locations, menu ids from list_menus."
    )]
    async fn assign_menu_location(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(args): Parameters<AssignLocation>,
    ) -> Result<CallToolResult, ErrorData> {
        let who = caller(&parts)?;
        reply(assign(&self.state, &who, args).await)
    }
}

/// Apply a partial menu edit: the service's update takes the whole name, so an absent
/// one is read back first (with the same access check).
async fn update(
    state: &AppState,
    who: &AuthedUser,
    args: UpdateMenu,
) -> Result<crate::admin::menus::MenuRef, AdminError> {
    let name = match args.name {
        Some(name) => name,
        None => service::get_one(state, who, args.id).await?.name,
    };
    let request = UpdateMenuRequest {
        name,
        slug: args.slug,
        auto_add_pages: args.auto_add_pages,
    };
    service::update(state, who, args.id, &request).await
}

async fn add_item(
    state: &AppState,
    who: &AuthedUser,
    args: AddMenuItem,
) -> Result<AddItemResponse, AdminError> {
    let menu_id = match (args.menu_id, args.location.as_deref()) {
        (Some(_), Some(_)) => return Err(both("menu_id", "location")),
        (Some(id), None) => id,
        (None, Some(location)) => menu_at(state, who, location).await?,
        (None, None) => {
            return Err(
                AdminError::BadRequest("give menu_id or location".to_owned()).on_field("menu_id"),
            );
        }
    };
    service::add_item(state, who, menu_id, &args.request()).await
}

/// The id of the menu a theme location shows, through the same listing the admin's
/// location screen reads.
async fn menu_at(state: &AppState, who: &AuthedUser, location: &str) -> Result<u64, AdminError> {
    let key = location.trim();
    let rows = service::locations(state, who).await?;
    let Some(row) = rows.iter().find(|r| r.location == key) else {
        let keys: Vec<&str> = rows
            .iter()
            .filter(|r| r.declared)
            .map(|r| r.location.as_str())
            .collect();
        return Err(AdminError::BadRequest(format!(
            "the theme has no menu location {key:?}; its locations are: {}",
            keys.join(", ")
        ))
        .on_field("location"));
    };
    row.menu.as_ref().map(|m| m.id).ok_or_else(|| {
        AdminError::BadRequest(format!(
            "no menu is assigned to the location {key:?}: create one with create_menu and show it there with assign_menu_location, or name a menu with menu_id"
        ))
        .on_field("location")
    })
}

async fn assign(
    state: &AppState,
    who: &AuthedUser,
    args: AssignLocation,
) -> Result<crate::admin::menus::AssignLocationResponse, AdminError> {
    let menu_id = match (args.menu_id, args.clear) {
        (Some(_), true) => return Err(both("menu_id", "clear")),
        (None, false) => {
            return Err(
                AdminError::BadRequest("give menu_id, or clear: true".to_owned())
                    .on_field("menu_id"),
            );
        }
        (menu_id, _) => menu_id,
    };
    service::assign_location(
        state,
        who,
        &args.location,
        &AssignLocationRequest { menu_id },
    )
    .await
}
