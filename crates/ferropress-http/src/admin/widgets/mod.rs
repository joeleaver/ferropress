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
//!   * per-widget lifecycle — [`create`] / [`update`] / [`delete`] — each acts on
//!     exactly one widget; [`update`] carries a terms-style `expected_rev`
//!     (mirrors the terms module's optimistic-concurrency token) and touches `title`+
//!     `config` ONLY, never `area`/`widget_order`.
//!   * ONE whole-board ordering endpoint — [`reorder`] — reassigns `area` +
//!     `widget_order` for LISTED EXISTING ids only; it can never create or
//!     delete a widget.
//!
//! Importing the menus whole-tree-reconcile machinery here would import its
//! delete-on-absent semantics into a domain of flat, relation-free rows — a
//! cross-area move or any stale client view would then silently destroy a
//! widget's config. The split contract removes that hazard structurally:
//! destruction requires an explicit [`delete`] call.
//!
//! Every endpoint is gated on [`Capability::ManageWidgets`] (Editor+) and
//! serialized under the ISOLATED [`AppState::widget_lock`] (see its doc: never
//! nested with `hierarchy_lock`/`taxonomy_lock`/`menu_lock` — a `Widget` touches
//! no page, term, or menu row).

use std::collections::{BTreeMap, HashMap, HashSet};

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use serde_json::Value as JsonValue;

use ferropress_core::WIDGET_TYPE;
use ferropress_core::role::Capability;
use ferropress_core::value::{FieldMap, Object, ObjectId, TypeName, Value};
use ferropress_render_form::{FormSchema, SettingRefs};
use ferropress_serve::widget_specs;

use super::{AdminError, AdminJson, AuthedUser};
use crate::AppState;
use crate::fields::{i32_field, str_field};

mod composite;
mod config;
mod rows;

use composite::{build_area_rows, compute_refs};
use config::{
    MAX_WIDGETS_PER_AREA, MAX_WIDGETS_TOTAL, build_config, validate_area_key, validate_title,
};
pub(super) use rows::load_widget_rows;
use rows::{bumped_meta, rev_of};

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

/// `GET /admin/api/widgets` — the single composite cold-session payload (MF14):
/// `{areas, widgets, kinds, refs}`. `open_widgets` (the Inc-3 admin view) always
/// refetches this on entry rather than relying on any other view's warmed state.
pub async fn composite_get(
    State(state): State<AppState>,
    who: AuthedUser,
) -> Result<Json<WidgetsCompositeDto>, AdminError> {
    who.require(Capability::ManageWidgets)?;

    let widgets = load_widget_rows(&state).await?;
    let areas = build_area_rows(&widgets, &state.theme.widget_areas());
    let kinds = widget_specs()
        .into_iter()
        .map(|s| WidgetKindDto {
            id: s.kind,
            label: s.label,
            description: s.description,
            schema: s.schema,
        })
        .collect();
    let refs = compute_refs(&state, &widgets).await?;

    Ok(Json(WidgetsCompositeDto {
        areas,
        widgets,
        kinds,
        refs,
    }))
}

/// `POST /admin/api/widgets` — create a widget: `kind` ∈ the registry (else 400),
/// `config` = the kind's schema defaults overlaid with the coerced submission
/// (MF11's document-replace), appended at `(max widget_order in area) + 1`.
/// Returns the full authoritative row.
pub async fn create(
    State(state): State<AppState>,
    who: AuthedUser,
    AdminJson(body): AdminJson<CreateWidgetRequest>,
) -> Result<Json<WidgetRow>, AdminError> {
    who.require(Capability::ManageWidgets)?;

    // ---- pure, pre-lock validation (MF17) --------------------------------
    let area = validate_area_key(&body.area)?;
    let title = validate_title(body.title.as_deref().unwrap_or(""))?;
    let specs = widget_specs();
    let spec = specs
        .iter()
        .find(|s| s.kind == body.kind)
        .ok_or_else(|| AdminError::BadRequest(format!("unknown widget kind {:?}", body.kind)))?;
    let submitted = body.config.unwrap_or_default();
    let config = build_config(spec, &submitted)?;

    // ---- capacity + placement, atomic under widget_lock ------------------
    let _guard = state.widget_lock.lock().await;
    let all = state.store.scan(&TypeName::from(WIDGET_TYPE)).await?;
    if all.len() >= MAX_WIDGETS_TOTAL {
        return Err(AdminError::BadRequest(format!(
            "the site may hold at most {MAX_WIDGETS_TOTAL} widgets"
        )));
    }
    let in_area: Vec<&Object> = all
        .iter()
        .filter(|o| str_field(o, "area").as_deref() == Some(area.as_str()))
        .collect();
    if in_area.len() >= MAX_WIDGETS_PER_AREA {
        return Err(AdminError::BadRequest(format!(
            "the area {area:?} may hold at most {MAX_WIDGETS_PER_AREA} widgets"
        )));
    }
    // `saturating_add` defends a poisoned row (widget_order == i32::MAX, only
    // reachable out-of-band — the API itself can never write past 50 per area)
    // from panicking a debug build or wrapping to i32::MIN in release, which
    // would silently render the "appended" widget FIRST after the next sort.
    let next_order = in_area
        .iter()
        .map(|o| i32_field(o, "widget_order"))
        .max()
        .map_or(0, |m| m.saturating_add(1));

    let mut fields: FieldMap = FieldMap::new();
    fields.insert("area".to_owned(), Value::String(area.clone()));
    fields.insert("widget_order".to_owned(), Value::I32(next_order));
    fields.insert("kind".to_owned(), Value::String(spec.kind.to_owned()));
    fields.insert("title".to_owned(), Value::String(title.clone()));
    fields.insert(
        "config".to_owned(),
        Value::Json(JsonValue::Object(config.clone())),
    );
    // No relations to settle (T7) — this Create IS the only event needed.
    fields.insert("meta".to_owned(), Value::Json(serde_json::json!({})));
    let id = state
        .store
        .create(&TypeName::from(WIDGET_TYPE), fields)
        .await?;

    Ok(Json(WidgetRow {
        id: id.0,
        area,
        widget_order: next_order,
        kind: spec.kind.to_owned(),
        title,
        config: JsonValue::Object(config),
        rev: 0,
    }))
}

/// `PUT /admin/api/widgets/{id}` — update `title` + `config` ONLY. Terms-style
/// `expected_rev`: 409 BEFORE any other work on a mismatch (the precedent is
/// `terms::service::update`'s `expected_rev` check), so a stale form can never silently clobber a concurrent edit.
/// Document-replace + kind-specific sanitize (MF11); the response echoes the
/// FINAL stored config so the author sees exactly what survived.
pub async fn update(
    State(state): State<AppState>,
    who: AuthedUser,
    Path(id): Path<u64>,
    AdminJson(body): AdminJson<UpdateWidgetRequest>,
) -> Result<Json<WidgetRow>, AdminError> {
    who.require(Capability::ManageWidgets)?;

    // Kind-independent, so this half of validation can run before the lock.
    let title = validate_title(&body.title)?;

    let _guard = state.widget_lock.lock().await;
    let current = state
        .store
        .get(&TypeName::from(WIDGET_TYPE), ObjectId(id))
        .await?;

    // Stale-rev refusal FIRST — right after the fresh read, before any other
    // work (the terms module's SF12 discipline).
    let current_rev = rev_of(&current);
    if body.expected_rev != current_rev {
        return Err(AdminError::Conflict(
            "this widget changed elsewhere — reload and re-apply".to_owned(),
        ));
    }

    let kind = str_field(&current, "kind").unwrap_or_default();
    let specs = widget_specs();
    let spec = specs.iter().find(|s| s.kind == kind).ok_or_else(|| {
        // MF9: an unknown-kind row is never silently dropped, but there is no
        // schema left to validate a config edit against — only DELETE is
        // offered for it (the composite GET still returns it, config intact).
        AdminError::BadRequest(format!(
            "widget {id} has kind {kind:?}, which this build does not recognize — it can only \
             be deleted, not edited"
        ))
    })?;

    let config = build_config(spec, &body.config)?;
    let (meta, new_rev) = bumped_meta(&current);

    let mut patch: FieldMap = FieldMap::new();
    patch.insert("title".to_owned(), Value::String(title.clone()));
    patch.insert(
        "config".to_owned(),
        Value::Json(JsonValue::Object(config.clone())),
    );
    patch.insert("meta".to_owned(), Value::Json(meta));
    state
        .store
        .update(&TypeName::from(WIDGET_TYPE), ObjectId(id), patch)
        .await?;

    Ok(Json(WidgetRow {
        id,
        area: str_field(&current, "area").unwrap_or_default(),
        widget_order: i32_field(&current, "widget_order"),
        kind: spec.kind.to_owned(),
        title,
        config: JsonValue::Object(config),
        rev: new_rev,
    }))
}

/// `DELETE /admin/api/widgets/{id}` — the ONLY way a widget is destroyed. 404 for
/// an id that never existed (an explicit `get` first, the menus module's precedent, so
/// this answers 404 rather than any store-specific delete-of-missing behavior).
pub async fn delete(
    State(state): State<AppState>,
    who: AuthedUser,
    Path(id): Path<u64>,
) -> Result<StatusCode, AdminError> {
    who.require(Capability::ManageWidgets)?;
    let _guard = state.widget_lock.lock().await;
    state
        .store
        .get(&TypeName::from(WIDGET_TYPE), ObjectId(id))
        .await?;
    state
        .store
        .delete(&TypeName::from(WIDGET_TYPE), ObjectId(id))
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// `PUT /admin/api/widgets/order` — body `{area_key: [id, ...], ...}`, covering
/// only the areas it touches. Reassigns `area` + `widget_order` for LISTED
/// EXISTING ids only, renumbering `0..n-1` per listed area; NEVER creates, NEVER
/// deletes. Structural 400s (T7/MF1):
///   * any listed id that does not exist;
///   * any widget CURRENTLY stored in a LISTED area but absent from the WHOLE
///     body (catches a concurrent add the client hasn't seen — an id moving IN
///     from an UNLISTED area is legal and needs no prior appearance);
///   * an id listed more than once anywhere in the body.
///
/// Returns the authoritative board state (every widget, the composite GET's
/// `widgets` shape).
pub async fn reorder(
    State(state): State<AppState>,
    who: AuthedUser,
    AdminJson(body): AdminJson<BTreeMap<String, Vec<u64>>>,
) -> Result<Json<Vec<WidgetRow>>, AdminError> {
    who.require(Capability::ManageWidgets)?;

    // ---- pure, pre-lock validation ---------------------------------------
    // The submitted list length for a listed area IS its exact resulting size
    // (this endpoint only ever moves EXISTING ids), so the per-area cap needs
    // no store read — `_inactive` gets no exemption (Owner Q&A #4).
    let mut validated: BTreeMap<String, Vec<u64>> = BTreeMap::new();
    let mut seen_ids: HashSet<u64> = HashSet::new();
    for (raw_area, ids) in &body {
        let area = validate_area_key(raw_area)?;
        if ids.len() > MAX_WIDGETS_PER_AREA {
            return Err(AdminError::BadRequest(format!(
                "the area {area:?} may hold at most {MAX_WIDGETS_PER_AREA} widgets"
            )));
        }
        for &wid in ids {
            if !seen_ids.insert(wid) {
                return Err(AdminError::BadRequest(format!(
                    "widget {wid} is listed more than once"
                )));
            }
        }
        // Two raw keys that TRIM to the same area (e.g. "sidebar" and " sidebar")
        // must not silently let the later one clobber the earlier one's list —
        // that would apply only half the body while returning 200.
        if validated.insert(area.clone(), ids.clone()).is_some() {
            return Err(AdminError::BadRequest(format!(
                "area {area:?} appears more than once in the request"
            )));
        }
    }

    let _guard = state.widget_lock.lock().await;
    let all = state.store.scan(&TypeName::from(WIDGET_TYPE)).await?;
    let by_id: HashMap<u64, &Object> = all.iter().map(|o| (o.id.0, o)).collect();

    // Every listed id must exist.
    for ids in validated.values() {
        for &wid in ids {
            if !by_id.contains_key(&wid) {
                return Err(AdminError::BadRequest(format!(
                    "widget {wid} does not exist"
                )));
            }
        }
    }

    // Every widget CURRENTLY in a LISTED area must appear somewhere in the body.
    let listed_areas: HashSet<&str> = validated.keys().map(String::as_str).collect();
    let mentioned: HashSet<u64> = validated.values().flatten().copied().collect();
    for obj in &all {
        let area = str_field(obj, "area").unwrap_or_default();
        if listed_areas.contains(area.as_str()) && !mentioned.contains(&obj.id.0) {
            return Err(AdminError::BadRequest(format!(
                "widget {} is currently in the listed area {area:?} but missing from the \
                 request — refetch and retry",
                obj.id.0
            )));
        }
    }

    // Apply: renumber 0..n-1 per listed area; skip a write that changes nothing.
    for (area, ids) in &validated {
        for (order, &wid) in ids.iter().enumerate() {
            let obj = by_id[&wid];
            let new_order = order as i32;
            if str_field(obj, "area").as_deref() == Some(area.as_str())
                && i32_field(obj, "widget_order") == new_order
            {
                continue;
            }
            let mut patch: FieldMap = FieldMap::new();
            patch.insert("area".to_owned(), Value::String(area.clone()));
            patch.insert("widget_order".to_owned(), Value::I32(new_order));
            state
                .store
                .update(&TypeName::from(WIDGET_TYPE), ObjectId(wid), patch)
                .await?;
        }
    }

    Ok(Json(load_widget_rows(&state).await?))
}
