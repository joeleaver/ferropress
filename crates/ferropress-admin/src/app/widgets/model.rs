//! The Widgets screen's pure logic: which widgets an area holds, the ordering
//! request a move sends, and the words the screen shows. No DOM, so it is tested
//! natively.

use serde_json::{Map, Value};

use super::super::api;
use super::super::reports::quoted;

/// The parking area's key (mirrors the server's `INACTIVE_AREA`).
pub(super) const INACTIVE_AREA: &str = "_inactive";

/// The widgets in `area`, top to bottom: `(widget_order, id)`, as the site renders them.
pub(super) fn in_area(widgets: &[api::WidgetRow], area: &str) -> Vec<api::WidgetRow> {
    let mut rows: Vec<api::WidgetRow> =
        widgets.iter().filter(|w| w.area == area).cloned().collect();
    rows.sort_by_key(|w| (w.widget_order, w.id));
    rows
}

/// Which way a widget moves within its area.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Step {
    Up,
    Down,
}

/// The ordering request that moves widget `id` one place within `area`, or `None`
/// when it is already at that end (or not in the area). Lists every widget the area
/// holds, as the server requires.
pub(super) fn step_body(
    widgets: &[api::WidgetRow],
    area: &str,
    id: u64,
    step: Step,
) -> Option<api::OrderBody> {
    let mut ids: Vec<u64> = in_area(widgets, area).iter().map(|w| w.id).collect();
    let at = ids.iter().position(|&w| w == id)?;
    let to = match step {
        Step::Up => at.checked_sub(1)?,
        Step::Down => Some(at + 1).filter(|&t| t < ids.len())?,
    };
    ids.swap(at, to);
    Some(api::OrderBody::from([(area.to_owned(), ids)]))
}

/// Whether widget `id` can move one place `step` within `area`.
pub(super) fn can_step(widgets: &[api::WidgetRow], area: &str, id: u64, step: Step) -> bool {
    step_body(widgets, area, id, step).is_some()
}

/// The ordering request that moves widget `id` from its area to the END of `to`:
/// both areas are listed in full (the source without it, the target with it last).
/// `None` when the widget is unknown or already in `to`.
pub(super) fn move_body(widgets: &[api::WidgetRow], id: u64, to: &str) -> Option<api::OrderBody> {
    let from = widgets.iter().find(|w| w.id == id)?.area.clone();
    if from == to {
        return None;
    }
    let source: Vec<u64> = in_area(widgets, &from)
        .iter()
        .map(|w| w.id)
        .filter(|&w| w != id)
        .collect();
    let mut target: Vec<u64> = in_area(widgets, to).iter().map(|w| w.id).collect();
    target.push(id);
    Some(api::OrderBody::from([
        (from, source),
        (to.to_owned(), target),
    ]))
}

/// The catalogue entry for `kind`, if this build knows it.
pub(super) fn kind_of<'a>(kinds: &'a [api::WidgetKind], kind: &str) -> Option<&'a api::WidgetKind> {
    kinds.iter().find(|k| k.id == kind)
}

/// The kind's display name; an unknown kind shows its stored id.
pub(super) fn kind_label(kinds: &[api::WidgetKind], kind: &str) -> String {
    match kind_of(kinds, kind) {
        Some(k) if !k.label.is_empty() => k.label.clone(),
        _ => kind.to_owned(),
    }
}

/// How the screen names a widget: its title, else its kind.
pub(super) fn widget_name(kinds: &[api::WidgetKind], w: &api::WidgetRow) -> String {
    let title = w.title.trim();
    if title.is_empty() {
        kind_label(kinds, &w.kind)
    } else {
        title.to_owned()
    }
}

/// What happened to the widget named `name` (`happened`: "was not saved"), named so
/// it still makes sense shown over another screen.
pub(super) fn widget_outcome(name: &str, happened: &str) -> String {
    format!("{} widget {happened}", quoted(name))
}

/// An area's display name. The parking area is "Inactive"; a stranded area shows its key.
pub(super) fn area_label(area: &api::WidgetAreaRow) -> String {
    if area.system {
        "Inactive".to_owned()
    } else if area.label.trim().is_empty() {
        area.key.clone()
    } else {
        area.label.clone()
    }
}

/// The small line under an area's name in the list.
pub(super) fn area_note(area: &api::WidgetAreaRow) -> String {
    if area.system {
        "kept, not shown".to_owned()
    } else if area.declared {
        area.key.clone()
    } else {
        "not in this theme".to_owned()
    }
}

/// The class of the line under an area's name: its key (a slug, set in mono) for
/// a theme's area, or a plain note for Inactive and a stranded area.
pub(super) fn area_note_class(area: &api::WidgetAreaRow) -> &'static str {
    if area.declared && !area.system {
        "case__key"
    } else {
        "case__sub"
    }
}

/// The sentence under the open area's heading.
pub(super) fn area_hint(area: &api::WidgetAreaRow) -> &'static str {
    if area.system {
        "Widgets here are kept with their settings but not shown on the site."
    } else if area.declared {
        "Shown on the site, top to bottom in this order."
    } else {
        "The active theme has no place for this area, so these widgets aren\u{2019}t shown. \
         Move them to another area or remove them."
    }
}

/// The open area's hint class: a stranded area's hint is a warning.
pub(super) fn hint_class(area: &api::WidgetAreaRow) -> &'static str {
    if area.declared || area.system {
        "stack__hint"
    } else {
        "stack__hint stack__hint--warn"
    }
}

/// The area list's CSS class for `area` (system and stranded areas are marked).
pub(super) fn area_class(area: &api::WidgetAreaRow) -> &'static str {
    if area.system {
        "case__item case__item--system"
    } else if !area.declared {
        "case__item case__item--stranded"
    } else {
        "case__item"
    }
}

/// The areas a widget can be moved to from the editor: every declared area and the
/// parking area, plus the one it is in (which may be stranded).
pub(super) fn area_choices(areas: &[api::WidgetAreaRow], current: &str) -> Vec<(String, String)> {
    areas
        .iter()
        .filter(|a| a.declared || a.system || a.key == current)
        .map(|a| (a.key.clone(), area_label(a)))
        .collect()
}

/// The area the screen opens on: the first the theme declares, else the first listed.
pub(super) fn first_area(areas: &[api::WidgetAreaRow]) -> String {
    areas
        .iter()
        .find(|a| a.declared)
        .or_else(|| areas.first())
        .map(|a| a.key.clone())
        .unwrap_or_else(|| INACTIVE_AREA.to_owned())
}

/// "1 widget" / "4 widgets".
pub(super) fn widget_count(n: usize) -> String {
    if n == 1 {
        "1 widget".to_owned()
    } else {
        format!("{n} widgets")
    }
}

/// The page header's count: widgets showing on the site (not parked or stranded).
pub(super) fn placed_count(areas: &[api::WidgetAreaRow], widgets: &[api::WidgetRow]) -> String {
    let shown = widgets
        .iter()
        .filter(|w| areas.iter().any(|a| a.key == w.area && a.declared))
        .count();
    format!("{shown} on the site")
}

/// A widget's stored settings as a map (anything but an object is none).
pub(super) fn config_map(config: &Value) -> Map<String, Value> {
    match config {
        Value::Object(map) => map.clone(),
        _ => Map::new(),
    }
}

/// The values the editor opens with: the kind's schema defaults overlaid with the stored
/// settings. A setting added to a kind after a widget was saved is absent from its row;
/// the site renders it with the default, so the form shows that default too, rather than
/// an empty field that a save would store. An unknown kind (no schema) opens as stored.
pub(super) fn opened_config(kind: Option<&api::WidgetKind>, config: &Value) -> Map<String, Value> {
    let mut opened = kind.map(|k| k.schema.defaults()).unwrap_or_default();
    opened.extend(config_map(config));
    opened
}

/// The update a save sends, or `None` when the title and settings are as opened.
///
/// `base` is the row as it was when the editor opened — never a later refresh of it
/// (a reorder or refetch updates rows while the editor stays open). Its `rev` is the
/// precondition, so a save over someone else's newer save is refused rather than
/// silently overwriting it. `kind` is its kind, whose defaults the editor opened with
/// ([`opened_config`]), so a form left as opened is no change.
pub(super) fn update_body<'a>(
    base: &api::WidgetRow,
    kind: Option<&api::WidgetKind>,
    title: &'a str,
    config: &'a Map<String, Value>,
) -> Option<api::UpdateWidgetBody<'a>> {
    let unchanged = title == base.title && *config == opened_config(kind, &base.config);
    (!unchanged).then_some(api::UpdateWidgetBody {
        expected_rev: base.rev,
        title,
        config,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn w(id: u64, area: &str, order: i32) -> api::WidgetRow {
        api::WidgetRow {
            id,
            area: area.to_owned(),
            widget_order: order,
            kind: "text".to_owned(),
            ..Default::default()
        }
    }

    fn area(key: &str, declared: bool, system: bool) -> api::WidgetAreaRow {
        api::WidgetAreaRow {
            key: key.to_owned(),
            label: if declared {
                key.to_uppercase()
            } else {
                String::new()
            },
            declared,
            system,
        }
    }

    fn board() -> Vec<api::WidgetRow> {
        // Stored order is not id order: the area reads 3, 1, 2.
        vec![
            w(1, "sidebar", 1),
            w(2, "sidebar", 2),
            w(3, "sidebar", 0),
            w(9, "footer", 0),
        ]
    }

    #[test]
    fn an_area_lists_its_widgets_in_stored_order() {
        let ids: Vec<u64> = in_area(&board(), "sidebar").iter().map(|w| w.id).collect();
        assert_eq!(ids, [3, 1, 2]);
        // Equal orders fall back to id, as the site does.
        let tied = [w(7, "a", 0), w(5, "a", 0)];
        assert_eq!(
            in_area(&tied, "a").iter().map(|w| w.id).collect::<Vec<_>>(),
            [5, 7]
        );
    }

    #[test]
    fn moving_up_or_down_sends_the_whole_area_swapped() {
        let up = step_body(&board(), "sidebar", 1, Step::Up).unwrap();
        assert_eq!(
            serde_json::to_value(&up).unwrap(),
            json!({"sidebar": [1, 3, 2]})
        );
        let down = step_body(&board(), "sidebar", 1, Step::Down).unwrap();
        assert_eq!(
            serde_json::to_value(&down).unwrap(),
            json!({"sidebar": [3, 2, 1]})
        );
    }

    #[test]
    fn the_ends_of_an_area_cannot_move_past_themselves() {
        assert!(!can_step(&board(), "sidebar", 3, Step::Up));
        assert!(!can_step(&board(), "sidebar", 2, Step::Down));
        assert!(!can_step(&board(), "footer", 9, Step::Down));
        assert!(
            !can_step(&board(), "sidebar", 9, Step::Up),
            "not in that area"
        );
        assert!(can_step(&board(), "sidebar", 3, Step::Down));
    }

    #[test]
    fn moving_to_another_area_lists_both_and_appends() {
        let body = move_body(&board(), 1, "footer").unwrap();
        assert_eq!(
            serde_json::to_value(&body).unwrap(),
            json!({"sidebar": [3, 2], "footer": [9, 1]})
        );
        // Into an empty area, and out of one left empty.
        let body = move_body(&board(), 9, INACTIVE_AREA).unwrap();
        assert_eq!(
            serde_json::to_value(&body).unwrap(),
            json!({"footer": [], "_inactive": [9]})
        );
        assert_eq!(move_body(&board(), 1, "sidebar"), None, "already there");
        assert_eq!(move_body(&board(), 42, "footer"), None, "unknown widget");
    }

    #[test]
    fn create_and_update_bodies_match_the_api() {
        let create = api::CreateWidgetBody {
            area: "sidebar",
            kind: "recent_posts",
        };
        assert_eq!(
            serde_json::to_value(&create).unwrap(),
            json!({"area": "sidebar", "kind": "recent_posts"})
        );
        let config = config_map(&json!({"count": 5, "show_date": true}));
        let update = api::UpdateWidgetBody {
            expected_rev: 4,
            title: "Latest",
            config: &config,
        };
        assert_eq!(
            serde_json::to_value(&update).unwrap(),
            json!({"expected_rev": 4, "title": "Latest", "config": {"count": 5, "show_date": true}})
        );
        assert!(config_map(&Value::Null).is_empty());
    }

    #[test]
    fn the_composite_response_reads_into_the_screen_types() {
        let wire = json!({
            "areas": [{"key": "sidebar", "label": "Sidebar", "declared": true, "system": false}],
            "widgets": [{"id": 1, "area": "sidebar", "widget_order": 0, "kind": "search",
                         "title": "", "config": {}, "rev": 2}],
            "kinds": [{"id": "search", "label": "Search", "description": "A search box.",
                       "schema": {"sections": []}}],
            "refs": {}
        });
        let c: api::WidgetsComposite = serde_json::from_value(wire).unwrap();
        assert_eq!(c.areas[0].key, "sidebar");
        assert_eq!(c.widgets[0].rev, 2);
        assert_eq!(c.kinds[0].label, "Search");
    }

    #[test]
    fn areas_read_as_the_screen_names_them() {
        let declared = area("sidebar", true, false);
        let parked = area(INACTIVE_AREA, false, true);
        let stranded = area("old-rail", false, false);
        assert_eq!(area_label(&declared), "SIDEBAR");
        assert_eq!(area_label(&parked), "Inactive");
        assert_eq!(area_label(&stranded), "old-rail");
        assert_eq!(area_note(&stranded), "not in this theme");
        // Only a theme's own area shows its key (set in mono); the others a note.
        assert_eq!(area_note(&declared), "sidebar");
        assert_eq!(area_note_class(&declared), "case__key");
        assert_eq!(area_note_class(&parked), "case__sub");
        assert_eq!(area_note_class(&stranded), "case__sub");
        assert_eq!(area_class(&parked), "case__item case__item--system");
        assert_eq!(area_class(&stranded), "case__item case__item--stranded");

        let areas = [parked.clone(), declared.clone(), stranded.clone()];
        assert_eq!(first_area(&areas), "sidebar");
        assert_eq!(first_area(&[]), INACTIVE_AREA);
        // A stranded area is offered only to the widget already in it.
        let keys = |cur| {
            area_choices(&areas, cur)
                .into_iter()
                .map(|(k, _)| k)
                .collect::<Vec<_>>()
        };
        assert_eq!(keys("sidebar"), [INACTIVE_AREA, "sidebar"]);
        assert_eq!(keys("old-rail"), [INACTIVE_AREA, "sidebar", "old-rail"]);
    }

    #[test]
    fn names_and_counts() {
        let kinds = vec![api::WidgetKind {
            id: "text".to_owned(),
            label: "Text".to_owned(),
            description: String::new(),
            schema: Default::default(),
        }];
        let mut row = w(1, "sidebar", 0);
        assert_eq!(widget_name(&kinds, &row), "Text");
        row.title = "  About  ".to_owned();
        assert_eq!(widget_name(&kinds, &row), "About");
        assert_eq!(kind_label(&kinds, "gone_kind"), "gone_kind");
        assert_eq!(
            widget_outcome("About", "was not saved"),
            "\u{201c}About\u{201d} widget was not saved"
        );
        assert_eq!(widget_count(1), "1 widget");
        assert_eq!(widget_count(0), "0 widgets");
        let areas = [
            area("sidebar", true, false),
            area(INACTIVE_AREA, false, true),
        ];
        let widgets = [w(1, "sidebar", 0), w(2, INACTIVE_AREA, 0), w(3, "old", 0)];
        assert_eq!(placed_count(&areas, &widgets), "1 on the site");
    }

    #[test]
    fn a_save_is_conditional_on_the_rev_the_editor_opened_at() {
        let base = api::WidgetRow {
            title: "Old".to_owned(),
            config: json!({"n": 1}),
            rev: 4,
            ..w(1, "sidebar", 0)
        };
        let same = config_map(&base.config);
        assert_eq!(update_body(&base, None, "Old", &same), None);
        let body = update_body(&base, None, "New", &same).expect("title changed");
        assert_eq!(body.expected_rev, 4);
        assert_eq!(body.title, "New");
        let changed = config_map(&json!({"n": 2}));
        let body = update_body(&base, None, "Old", &changed).expect("config changed");
        assert_eq!((body.expected_rev, body.config), (4, &changed));
    }

    /// A Search widget with a placeholder setting, as the server's registry ships it.
    fn search_kind() -> api::WidgetKind {
        serde_json::from_value(json!({
            "id": "search", "label": "Search", "description": "A search box.",
            "schema": {"sections": [{"id": "search", "title": "", "fields": [{
                "key": "placeholder", "label": "Placeholder", "default": "Search",
                "widget": {"type": "text", "format": "plain"}
            }]}]}
        }))
        .expect("a kind as the server sends it")
    }

    #[test]
    fn the_editor_opens_with_defaults_under_what_is_stored() {
        let kind = search_kind();
        // Saved before the setting existed: the form shows the default the site renders.
        let opened = opened_config(Some(&kind), &json!({}));
        assert_eq!(Value::Object(opened), json!({"placeholder": "Search"}));
        // A stored value, an empty one included, wins over the default.
        let opened = opened_config(Some(&kind), &json!({"placeholder": ""}));
        assert_eq!(Value::Object(opened), json!({"placeholder": ""}));
        let opened = opened_config(Some(&kind), &json!({"placeholder": "Find"}));
        assert_eq!(Value::Object(opened), json!({"placeholder": "Find"}));
        // An unknown kind opens as stored.
        let opened = opened_config(None, &json!({"n": 1}));
        assert_eq!(Value::Object(opened), json!({"n": 1}));
    }

    #[test]
    fn a_form_left_with_its_filled_in_default_is_no_change() {
        let kind = search_kind();
        let base = api::WidgetRow {
            kind: "search".to_owned(),
            config: json!({}),
            ..w(1, "sidebar", 0)
        };
        let opened = opened_config(Some(&kind), &base.config);
        assert_eq!(update_body(&base, Some(&kind), "", &opened), None);
        let cleared = config_map(&json!({"placeholder": ""}));
        let body = update_body(&base, Some(&kind), "", &cleared).expect("cleared is a change");
        assert_eq!(body.config, &cleared);
    }
}
