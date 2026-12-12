//! The widget service: list the board, create, update, delete, reorder/move. Every rule
//! and write behind the admin widget routes, callable by any admin surface (the HTTP
//! handlers in [`super`] and the MCP tools) with the caller's [`AuthedUser`]; the
//! [`Capability::ManageWidgets`] check and the [`AppState::widget_lock`] discipline live
//! here, never in a handler.

use std::collections::{BTreeMap, HashMap, HashSet};

use serde_json::Value as JsonValue;

use ferropress_core::WIDGET_TYPE;
use ferropress_core::id_fence::delete_retiring_id;
use ferropress_core::media_usage::{self, HolderKind};
use ferropress_core::role::Capability;
use ferropress_core::value::{FieldMap, Object, ObjectId, TypeName, Value};
use ferropress_serve::widget_specs;

use super::composite::{build_area_rows, compute_refs};
use super::config::{
    MAX_WIDGETS_PER_AREA, MAX_WIDGETS_TOTAL, build_config, validate_area_key, validate_title,
};
use super::rows::{bumped_meta, load_widget_rows, rev_of, widget_row_from_object};
use super::{
    CreateWidgetRequest, UpdateWidgetRequest, WidgetKindDto, WidgetRow, WidgetsCompositeDto,
};
use crate::AppState;
use crate::admin::media_holders::{MediaFields, usage_error};
use crate::admin::{AdminError, AuthedUser};
use crate::fields::{i32_field, str_field};

/// The widget board (`GET /admin/api/widgets`), the single composite cold-session
/// payload (MF14): `{areas, widgets, kinds, refs}`. `open_widgets` (the Inc-3 admin view) always
/// refetches this on entry rather than relying on any other view's warmed state.
pub async fn board(state: &AppState, who: &AuthedUser) -> Result<WidgetsCompositeDto, AdminError> {
    who.require(Capability::ManageWidgets)?;

    let widgets = load_widget_rows(state).await?;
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
    let refs = compute_refs(state, &widgets).await?;

    Ok(WidgetsCompositeDto {
        areas,
        widgets,
        kinds,
        refs,
    })
}

/// One widget, as the board lists it. Needs [`Capability::ManageWidgets`]; an id that
/// names no widget is not found. (No admin route reads a single widget, the board
/// carries them all; this is for surfaces that edit one, such as an MCP partial update.)
pub async fn get(state: &AppState, who: &AuthedUser, id: u64) -> Result<WidgetRow, AdminError> {
    who.require(Capability::ManageWidgets)?;
    let obj = state
        .store
        .get(&TypeName::from(WIDGET_TYPE), ObjectId(id))
        .await?;
    Ok(widget_row_from_object(&obj))
}

/// Create a widget (`POST /admin/api/widgets`): `kind` ∈ the registry (else 400),
/// `config` = the kind's schema defaults overlaid with the coerced submission
/// (MF11's document-replace), appended at `(max widget_order in area) + 1`.
/// Returns the full authoritative row.
pub async fn create(
    state: &AppState,
    who: &AuthedUser,
    body: CreateWidgetRequest,
) -> Result<WidgetRow, AdminError> {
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
    // The widget and its media usage set in one transaction (`media_holders`).
    let media = MediaFields::of(state);
    let id = media_usage::create_holder(state.store.as_ref(), HolderKind::Widget, fields, |f| {
        media.refs(HolderKind::Widget, f)
    })
    .await
    .map_err(|e| usage_error(e, |_| "config"))?;

    Ok(WidgetRow {
        id: id.0,
        area,
        widget_order: next_order,
        kind: spec.kind.to_owned(),
        title,
        config: JsonValue::Object(config),
        rev: 0,
    })
}

/// Update a widget (`PUT /admin/api/widgets/{id}`): `title` + `config` ONLY. Terms-style
/// `expected_rev`: 409 BEFORE any other work on a mismatch (the precedent is
/// `terms::service::update`'s `expected_rev` check), so a stale form can never
/// silently clobber a concurrent edit.
/// Document-replace + kind-specific sanitize (MF11); the response echoes the
/// FINAL stored config so the author sees exactly what survived.
pub async fn update(
    state: &AppState,
    who: &AuthedUser,
    id: u64,
    body: UpdateWidgetRequest,
) -> Result<WidgetRow, AdminError> {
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
    // The config and the widget's media usage set in one transaction (`media_holders`).
    let media = MediaFields::of(state);
    media_usage::update_holder(
        state.store.as_ref(),
        HolderKind::Widget,
        ObjectId(id),
        patch,
        |f| media.refs(HolderKind::Widget, f),
    )
    .await
    .map_err(|e| usage_error(e, |_| "config"))?;

    Ok(WidgetRow {
        id,
        area: str_field(&current, "area").unwrap_or_default(),
        widget_order: i32_field(&current, "widget_order"),
        kind: spec.kind.to_owned(),
        title,
        config: JsonValue::Object(config),
        rev: new_rev,
    })
}

/// Delete a widget (`DELETE /admin/api/widgets/{id}`), the ONLY way a widget is
/// destroyed. 404 for an id that never existed (an explicit `get` first, the menus module's precedent, so
/// this answers 404 rather than any store-specific delete-of-missing behavior).
pub async fn delete(state: &AppState, who: &AuthedUser, id: u64) -> Result<(), AdminError> {
    who.require(Capability::ManageWidgets)?;
    let _guard = state.widget_lock.lock().await;
    state
        .store
        .get(&TypeName::from(WIDGET_TYPE), ObjectId(id))
        .await?;
    // Retired, never reused (`ferropress_core::id_fence`).
    delete_retiring_id(
        state.store.as_ref(),
        &TypeName::from(WIDGET_TYPE),
        ObjectId(id),
    )
    .await?;
    Ok(())
}

/// Reorder and move widgets (`PUT /admin/api/widgets/order`): body
/// `{area_key: [id, ...], ...}`, covering only the areas it touches. Reassigns `area` + `widget_order` for LISTED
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
    state: &AppState,
    who: &AuthedUser,
    body: &BTreeMap<String, Vec<u64>>,
) -> Result<Vec<WidgetRow>, AdminError> {
    who.require(Capability::ManageWidgets)?;

    // ---- pure, pre-lock validation ---------------------------------------
    // The submitted list length for a listed area IS its exact resulting size
    // (this endpoint only ever moves EXISTING ids), so the per-area cap needs
    // no store read — `_inactive` gets no exemption (Owner Q&A #4).
    let mut validated: BTreeMap<String, Vec<u64>> = BTreeMap::new();
    let mut seen_ids: HashSet<u64> = HashSet::new();
    for (raw_area, ids) in body {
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

    load_widget_rows(state).await
}
