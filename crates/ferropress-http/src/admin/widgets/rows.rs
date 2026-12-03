//! Reading stored widget rows and their optimistic-concurrency revision.

use ferropress_core::WIDGET_TYPE;
use ferropress_core::value::{Object, TypeName, Value};

use super::WidgetRow;
use crate::AppState;
use crate::admin::AdminError;
use crate::fields::{i32_field, json_field, str_field};

/// Every widget, sorted `(area, widget_order, id)` (MF21 determinism — the
/// deterministic tiebreak two widgets sharing an ordinal need).
pub(crate) async fn load_widget_rows(state: &AppState) -> Result<Vec<WidgetRow>, AdminError> {
    let mut rows: Vec<WidgetRow> = state
        .store
        .scan(&TypeName::from(WIDGET_TYPE))
        .await?
        .iter()
        .map(widget_row_from_object)
        .collect();
    rows.sort_by(|a, b| {
        a.area
            .cmp(&b.area)
            .then(a.widget_order.cmp(&b.widget_order))
            .then(a.id.cmp(&b.id))
    });
    Ok(rows)
}

pub(super) fn widget_row_from_object(obj: &Object) -> WidgetRow {
    WidgetRow {
        id: obj.id.0,
        area: str_field(obj, "area").unwrap_or_default(),
        widget_order: i32_field(obj, "widget_order"),
        kind: str_field(obj, "kind").unwrap_or_default(),
        title: str_field(obj, "title").unwrap_or_default(),
        config: json_field(obj, "config").unwrap_or_else(|| serde_json::json!({})),
        rev: rev_of(obj),
    }
}

/// The current `Widget.meta._rev` counter (default `0` for a never-touched
/// widget) — the [`UpdateWidgetRequest::expected_rev`] token, and what
/// [`WidgetRow`] echoes. Unlike the terms module's `rev_of`, a freshly created widget
/// starts at `0` (not `1`): create never calls a settle-touch (T7 — no relation
/// to settle), so there is no second write to bump it during creation.
pub(super) fn rev_of(obj: &Object) -> i64 {
    match obj.get("meta") {
        Some(Value::Json(j)) => j
            .get("_rev")
            .and_then(serde_json::Value::as_i64)
            .unwrap_or(0),
        _ => 0,
    }
}

/// The NEXT `meta` JSON value with `_rev` incremented by one from `obj`'s CURRENT
/// meta (preserving any other meta keys), plus that new rev. Mirrors the terms module's
/// `bumped_meta` — bumped in the SAME patch as the scalar update, so `update`'s
/// own write IS what advances the precondition token (no separate touch call:
/// a `Widget` has no relation to settle).
pub(super) fn bumped_meta(obj: &Object) -> (serde_json::Value, i64) {
    let mut meta = match obj.get("meta") {
        Some(Value::Json(j)) if j.is_object() => j.clone(),
        _ => serde_json::json!({}),
    };
    let rev = rev_of(obj) + 1;
    meta.as_object_mut()
        .expect("meta is an object by construction above")
        .insert("_rev".to_owned(), serde_json::Value::from(rev));
    (meta, rev)
}
