//! Widget admin CRUD — the WordPress *Appearance → Widgets* surface, backend half.
//!
//! A [`Widget`](ferropress_core::Widget) is a classic typed sidebar/rail widget:
//! one relation-free row with a `kind`-tagged `config` blob, an `area` string
//! binding it to a theme-declared (or the reserved `_inactive` parking) rail, and
//! a `widget_order` ordinal within that area. Unlike menus/terms, a `Widget` has
//! NO SDL relations — every mutation (create/update/delete/reorder) is therefore
//! its OWN eventful `ChangeEvent`, so there is no `touch_*` settle-write anywhere
//! in this module (contrast the menus module's `touch_menu`, needed only because a menu
//! edit's relation `link`/`unlink` calls are eventless).
//!
//! The write contract is deliberately SPLIT (the T7 design ruling), not a
//! whole-area reconcile PUT like menus' whole-tree save:
//!   * per-widget lifecycle — [`service::create`] / [`service::update`] /
//!     [`service::delete`] — each acts on exactly one widget; [`service::update`]
//!     carries a terms-style `expected_rev` (mirrors the terms module's
//!     optimistic-concurrency token) and touches `title`+`config` ONLY, never
//!     `area`/`widget_order`.
//!   * ONE whole-board ordering endpoint — [`service::reorder`] — reassigns `area` +
//!     `widget_order` for LISTED EXISTING ids only; it can never create or
//!     delete a widget.
//!
//! Importing the menus whole-tree-reconcile machinery here would import its
//! delete-on-absent semantics into a domain of flat, relation-free rows — a
//! cross-area move or any stale client view would then silently destroy a
//! widget's config. The split contract removes that hazard structurally:
//! destruction requires an explicit [`service::delete`] call.
//!
//! Every endpoint is gated on [`Capability::ManageWidgets`](ferropress_core::role::Capability::ManageWidgets) (Editor+) and
//! serialized under the ISOLATED [`AppState::widget_lock`] (see its doc: never
//! nested with `hierarchy_lock`/`taxonomy_lock`/`menu_lock` — a `Widget` touches
//! no page, term, or menu row).

use std::collections::BTreeMap;

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use serde_json::Value as JsonValue;

use ferropress_render_form::{FormSchema, SettingRefs};

use super::{AdminError, AdminJson, AuthedUser};
use crate::AppState;

mod composite;
mod config;
mod rows;
pub mod service;

pub(super) use rows::load_widget_rows;

// ---- DTOs -------------------------------------------------------------------

/// One widget row on the wire — the composite GET's `widgets` array AND every
/// per-widget write's authoritative response. `rev` is `Widget.meta._rev` (the
/// [`UpdateWidgetRequest::expected_rev`] optimistic-concurrency token, the terms module's
/// SF12 idiom).
#[derive(Clone, Serialize)]
pub struct WidgetRow {
    pub id: u64,
    pub area: String,
    pub widget_order: i32,
    /// The stored kind string, ALWAYS included — even when it names no kind the
    /// current build's [`widget_specs`] registry knows (MF9's admin half): the
    /// row is never filtered out, so it stays editable-by-delete and visible.
    pub kind: String,
    pub title: String,
    pub config: serde_json::Value,
    pub rev: i64,
}

/// One area row in the composite GET's `areas` list: a theme-DECLARED area, the
/// reserved [`INACTIVE_AREA`](ferropress_serve::INACTIVE_AREA) parking column (`system: true`), or a STRANDED area
/// (a distinct `Widget.area` value that is neither) — the menus `locations`
/// `declared: false` row shape (`menus::service::locations`), with `system` as the extra
/// flag distinguishing the permanent parking column from a genuinely orphaned one.
#[derive(Serialize)]
pub struct WidgetAreaRow {
    pub key: String,
    pub label: String,
    pub declared: bool,
    pub system: bool,
}

/// One entry in the composite GET's `kinds` catalogue — straight off
/// [`widget_specs`], serialized the same way settings/plugin config ship a
/// [`FormSchema`]. The admin NEVER compiles its own copy of this list into wasm.
#[derive(Serialize)]
pub struct WidgetKindDto {
    pub id: &'static str,
    pub label: &'static str,
    pub description: &'static str,
    pub schema: FormSchema,
}

/// `GET /admin/api/widgets` response — the ONE cold-session payload (MF14).
#[derive(Serialize)]
pub struct WidgetsCompositeDto {
    pub areas: Vec<WidgetAreaRow>,
    pub widgets: Vec<WidgetRow>,
    pub kinds: Vec<WidgetKindDto>,
    pub refs: SettingRefs,
}

/// `POST /admin/api/widgets` body.
#[derive(Deserialize)]
pub struct CreateWidgetRequest {
    pub area: String,
    pub kind: String,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub config: Option<serde_json::Map<String, JsonValue>>,
}

/// `PUT /admin/api/widgets/{id}` body — title+config ONLY, never area/order (T7).
/// `expected_rev` is REQUIRED (unlike the terms module's optional back-compat token):
/// this is a brand-new contract with no pre-existing client to stay compatible
/// with, so every save is precondition-checked, always.
#[derive(Deserialize)]
pub struct UpdateWidgetRequest {
    pub expected_rev: i64,
    pub title: String,
    pub config: serde_json::Map<String, JsonValue>,
}

// ---- handlers -----------------------------------------------------------------
// Each one parses the request, calls [`service`] as the signed-in user, and shapes the
// answer; every rule lives in the service.

/// `GET /admin/api/widgets` — see [`service::board`].
pub async fn composite_get(
    State(state): State<AppState>,
    who: AuthedUser,
) -> Result<Json<WidgetsCompositeDto>, AdminError> {
    service::board(&state, &who).await.map(Json)
}

/// `POST /admin/api/widgets` — see [`service::create`].
pub async fn create(
    State(state): State<AppState>,
    who: AuthedUser,
    AdminJson(body): AdminJson<CreateWidgetRequest>,
) -> Result<Json<WidgetRow>, AdminError> {
    service::create(&state, &who, body).await.map(Json)
}

/// `PUT /admin/api/widgets/{id}` — see [`service::update`].
pub async fn update(
    State(state): State<AppState>,
    who: AuthedUser,
    Path(id): Path<u64>,
    AdminJson(body): AdminJson<UpdateWidgetRequest>,
) -> Result<Json<WidgetRow>, AdminError> {
    service::update(&state, &who, id, body).await.map(Json)
}

/// `DELETE /admin/api/widgets/{id}` — see [`service::delete`]. 204 on success.
pub async fn delete(
    State(state): State<AppState>,
    who: AuthedUser,
    Path(id): Path<u64>,
) -> Result<StatusCode, AdminError> {
    service::delete(&state, &who, id).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// `PUT /admin/api/widgets/order` — see [`service::reorder`].
pub async fn reorder(
    State(state): State<AppState>,
    who: AuthedUser,
    AdminJson(body): AdminJson<BTreeMap<String, Vec<u64>>>,
) -> Result<Json<Vec<WidgetRow>>, AdminError> {
    service::reorder(&state, &who, &body).await.map(Json)
}
