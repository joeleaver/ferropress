//! Nav-menu admin CRUD — the WordPress *Appearance → Menus* surface, backend half.
//!
//! A [`Menu`](ferropress_core::Menu) is a named container for an ordered, nestable
//! tree of [`MenuItem`](ferropress_core::MenuItem)s. Each item points at a typed
//! [`LinkTarget`](ferropress_core::LinkTarget) (a Post / Page / taxonomy Term / a
//! custom URL) serialized as JSON into the item's `target` `String` column. Which theme
//! *location* a menu appears in is a SEPARATE assignment
//! ([`MenuLocation`](ferropress_core::MenuLocation)) — a menu carries no location
//! itself.
//!
//! Every endpoint is gated on `Capability::ManageMenus` (Editor+). The item tree
//! is edited by a single **whole-tree PUT** (`/menus/{id}/items`): the client sends
//! the FULL desired forest, with the `rev` it read it at (a stale one is a 409, so the
//! replace never drops a change made in between), and the server reconciles it (delete-absent, upsert-
//! present, set parent + contiguous `item_order` in one topological pass) under the
//! [`menu_lock`](crate::AppState::menu_lock). The desired-state shape makes the PUT
//! idempotent and safely re-submittable after a partial failure — rhypedb has no
//! multi-object transaction, so the N per-item writes are individually committed.
//!
//! Two invariants are enforced BEFORE any write: the submitted forest is validated
//! in memory (unique client ids, every parent present, no cycle, depth ≤
//! `MAX_MENU_DEPTH`, count ≤ `MAX_MENU_ITEMS`; see `forest`); and every `Custom` URL
//! passes the scheme allow-list ([`ferropress_core::sanitize_href`] — the write-time
//! half of the two-layer XSS guard; render-time autoescape is the other).
//!
//! The handlers here only parse the request and shape the response; every operation,
//! rule, capability check and lock lives in [`service`], the layer any other admin
//! surface (MCP) calls too, with the caller's [`AuthedUser`].

mod auto_add;
mod display;
mod forest;
pub(crate) use forest::{MAX_MENU_DEPTH, MAX_MENU_ITEMS};
mod model;
pub mod service;
mod store;
mod targeting;

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;

use super::{AdminError, AdminJson, AuthedUser};
use crate::AppState;

pub(crate) use auto_add::auto_add_top_level_page;
pub use model::{
    AddItemRequest, AddItemResponse, AssignLocationRequest, AssignLocationResponse,
    CreateMenuRequest, LinkCandidate, LinkCandidateQuery, LinkCandidatesResponse, MenuDetail,
    MenuItemNode, MenuLocationRow, MenuRef, MenuSummary, ResolvedTarget, SaveItemsRequest,
    UpdateMenuRequest,
};
pub(crate) use targeting::{TargetingItem, items_targeting};

/// `GET /admin/api/menus` — every menu with its item count, name-sorted.
pub async fn list(
    State(state): State<AppState>,
    who: AuthedUser,
) -> Result<Json<Vec<MenuSummary>>, AdminError> {
    Ok(Json(service::list(&state, &who).await?))
}

/// `GET /admin/api/menus/{id}` — one menu + its item forest, ready to edit.
pub async fn get_one(
    State(state): State<AppState>,
    who: AuthedUser,
    Path(id): Path<u64>,
) -> Result<Json<MenuDetail>, AdminError> {
    Ok(Json(service::get_one(&state, &who, id).await?))
}

/// `POST /admin/api/menus` — create a menu (empty; items are added via the item PUT).
pub async fn create(
    State(state): State<AppState>,
    who: AuthedUser,
    AdminJson(body): AdminJson<CreateMenuRequest>,
) -> Result<Json<MenuRef>, AdminError> {
    Ok(Json(service::create(&state, &who, &body).await?))
}

/// `PUT /admin/api/menus/{id}` — rename a menu (and optionally re-slug it).
pub async fn update(
    State(state): State<AppState>,
    who: AuthedUser,
    Path(id): Path<u64>,
    AdminJson(body): AdminJson<UpdateMenuRequest>,
) -> Result<Json<MenuRef>, AdminError> {
    Ok(Json(service::update(&state, &who, id, &body).await?))
}

/// `DELETE /admin/api/menus/{id}` — delete a menu, 204.
pub async fn delete(
    State(state): State<AppState>,
    who: AuthedUser,
    Path(id): Path<u64>,
) -> Result<StatusCode, AdminError> {
    service::delete(&state, &who, id).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// `PUT /admin/api/menus/{id}/items` — reconcile the menu's item tree to the FULL
/// desired forest in the body; 200 with the reconciled menu. The body's `rev` is
/// required (400 without it, 409 when stale; see [`service::save_items`]).
pub async fn save_items(
    State(state): State<AppState>,
    who: AuthedUser,
    Path(id): Path<u64>,
    AdminJson(body): AdminJson<SaveItemsRequest>,
) -> Result<Json<MenuDetail>, AdminError> {
    Ok(Json(service::save_items(&state, &who, id, &body).await?))
}

/// `GET /admin/api/menus/link-candidates` — the published targets for the "add item"
/// picker.
pub async fn link_candidates(
    State(state): State<AppState>,
    who: AuthedUser,
    Query(query): Query<LinkCandidateQuery>,
) -> Result<Json<LinkCandidatesResponse>, AdminError> {
    Ok(Json(service::link_candidates(&state, &who, &query).await?))
}

/// `GET /admin/api/menus/locations` — every declared location with its bound menu.
pub async fn locations(
    State(state): State<AppState>,
    who: AuthedUser,
) -> Result<Json<Vec<MenuLocationRow>>, AdminError> {
    Ok(Json(service::locations(&state, &who).await?))
}

/// `PUT /admin/api/menus/locations/{location}` — bind a location to a menu, or clear it.
pub async fn assign_location(
    State(state): State<AppState>,
    who: AuthedUser,
    Path(location): Path<String>,
    AdminJson(body): AdminJson<AssignLocationRequest>,
) -> Result<Json<AssignLocationResponse>, AdminError> {
    Ok(Json(
        service::assign_location(&state, &who, &location, &body).await?,
    ))
}
