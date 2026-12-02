//! Assembling the composite GET: the area list (declared, parking, stranded) and the
//! `refs` the widget forms' pickers resolve against.

use std::collections::{BTreeSet, HashMap, HashSet};

use serde_json::Value as JsonValue;

use ferropress_render_form::{ControlKind, Field, FormSchema, FormSection, SettingRefs};
use ferropress_serve::{INACTIVE_AREA, WidgetSpec, widget_specs};

use super::{WidgetAreaRow, WidgetRow};
use crate::AppState;
use crate::admin::AdminError;
use crate::admin::setting_refs::resolve_refs;

/// Assemble the composite GET's `areas`: every DECLARED area (`declared: true`),
/// the reserved [`INACTIVE_AREA`] parking column (`system: true`), then every
/// STRANDED area — a distinct stored `Widget.area` that is neither declared nor
/// `_inactive` — alphabetically (the menus `locations` `declared: false` shape).
pub(super) fn build_area_rows(
    widgets: &[WidgetRow],
    declared: &[(String, String)],
) -> Vec<WidgetAreaRow> {
    let declared_keys: HashSet<&str> = declared.iter().map(|(k, _)| k.as_str()).collect();

    let mut areas: Vec<WidgetAreaRow> = declared
        .iter()
        .map(|(key, label)| WidgetAreaRow {
            key: key.clone(),
            label: label.clone(),
            declared: true,
            system: false,
        })
        .collect();

    areas.push(WidgetAreaRow {
        key: INACTIVE_AREA.to_owned(),
        label: "Inactive".to_owned(),
        declared: false,
        system: true,
    });

    let stored_areas: BTreeSet<&str> = widgets.iter().map(|w| w.area.as_str()).collect();
    for area in stored_areas {
        if declared_keys.contains(area) || area == INACTIVE_AREA {
            continue;
        }
        areas.push(WidgetAreaRow {
            key: area.to_owned(),
            label: area.to_owned(),
            declared: false,
            system: false,
        });
    }

    areas
}

/// Resolve the composite GET's `refs` sidecar through the SAME resolver settings/
/// plugin config use (MF4 admin half) — never a second, drifting implementation.
/// [`resolve_refs`] takes exactly one `(schema, values)` pair, so this builds ONE
/// synthetic schema covering every distinct `EntityRef` entity the REGISTRY's
/// schemas declare (today: `"menu"` — resolved from the registry, not from stored
/// rows, so the picker's option list is available even with zero widgets yet) and
/// every distinct `MediaPicker` id a STORED row actually has set (walked
/// generically per-kind, not a hardcoded field name, so a future kind gaining a
/// second `MediaPicker` field needs no change here).
pub(super) async fn compute_refs(
    state: &AppState,
    widgets: &[WidgetRow],
) -> Result<SettingRefs, AdminError> {
    let specs = widget_specs();
    let spec_by_kind: HashMap<&str, &WidgetSpec> = specs.iter().map(|s| (s.kind, s)).collect();

    let entities: BTreeSet<String> = specs
        .iter()
        .flat_map(|s| s.schema.fields())
        .filter_map(|f| match &f.widget {
            ControlKind::EntityRef { entity } => Some(entity.clone()),
            _ => None,
        })
        .collect();

    let mut media_ids: BTreeSet<u64> = BTreeSet::new();
    for w in widgets {
        let Some(spec) = spec_by_kind.get(w.kind.as_str()) else {
            continue; // unknown kind (MF9): nothing to resolve
        };
        for field in spec.schema.fields() {
            if matches!(field.widget, ControlKind::MediaPicker)
                && let Some(id) = w.config.get(&field.key).and_then(JsonValue::as_u64)
            {
                media_ids.insert(id);
            }
        }
    }

    let mut fields = Vec::with_capacity(entities.len() + media_ids.len());
    let mut values = serde_json::Map::new();
    for entity in entities {
        let key = format!("__entity_ref_{entity}");
        values.insert(key.clone(), JsonValue::Null);
        fields.push(synthetic_field(key, ControlKind::EntityRef { entity }));
    }
    for (i, id) in media_ids.into_iter().enumerate() {
        let key = format!("__media_{i}");
        values.insert(key.clone(), JsonValue::from(id));
        fields.push(synthetic_field(key, ControlKind::MediaPicker));
    }

    let synthetic = FormSchema {
        sections: vec![FormSection {
            id: "widgets-refs".to_owned(),
            title: String::new(),
            help: None,
            fields,
        }],
    };
    resolve_refs(state, &synthetic, &values).await
}

pub(super) fn synthetic_field(key: String, widget: ControlKind) -> Field {
    Field {
        key,
        label: String::new(),
        help: None,
        default: JsonValue::Null,
        widget,
        visible_when: None,
    }
}
