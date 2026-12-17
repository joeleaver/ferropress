//! The widget registry's invariants: the roster, the ids, and every kind's config schema.

use ferropress_render_form::{ControlKind, FormSchema};

use super::specs::widget_specs;

#[test]
fn exactly_thirteen_kinds() {
    assert_eq!(widget_specs().len(), 13);
}

#[test]
fn kind_ids_are_unique_and_snake_case() {
    let specs = widget_specs();
    let mut seen = std::collections::HashSet::new();
    for spec in &specs {
        assert!(
            is_snake_case(spec.kind),
            "{:?} is not snake_case",
            spec.kind
        );
        assert!(
            seen.insert(spec.kind),
            "duplicate widget kind id {:?}",
            spec.kind
        );
    }

    fn is_snake_case(s: &str) -> bool {
        !s.is_empty()
            && !s.starts_with('_')
            && !s.ends_with('_')
            && !s.contains("__")
            && s.bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
    }
}

/// The exact roster, order-independent — a guard against a silent
/// rename or drop as much as against a silent addition.
#[test]
fn roster_matches_the_registered_set() {
    let ids: std::collections::HashSet<&str> = widget_specs().iter().map(|s| s.kind).collect();
    let expected: std::collections::HashSet<&str> = [
        "text",
        "custom_html",
        "newsletter",
        "recent_posts",
        "recent_comments",
        "archives",
        "categories",
        "tag_cloud",
        "nav_menu",
        "pages",
        "search",
        "meta",
        "image",
    ]
    .into_iter()
    .collect();
    assert_eq!(ids, expected);
}

/// MF24 permanent guard: `title` is a `Widget` entity column, never a
/// config key. If a future kind schema declares one, this must fail.
#[test]
fn widget_specs_never_declare_a_title_field() {
    for spec in widget_specs() {
        for field in spec.schema.fields() {
            assert_ne!(
                field.key, "title",
                "kind {:?} declares a config field named `title` — title is a \
                 host-rendered entity column (MF24), never a schema field",
                spec.kind
            );
        }
    }
}

/// T8 ruling: `action` is compose-time-only context (`Option<String>`,
/// filled by a future provider plugin), never a config key an author can
/// set — its ABSENCE from the schema is what makes the deferral honest
/// (an author can't fake-configure a submission endpoint that doesn't
/// exist).
#[test]
fn newsletter_has_no_action_field() {
    let newsletter = widget_specs()
        .into_iter()
        .find(|s| s.kind == "newsletter")
        .expect("newsletter kind exists");
    assert!(newsletter.schema.field("action").is_none());
}

/// The newsletter deferral copy must land in BOTH of T8's mandatory
/// places: the add-picker description AND the schema's section help.
#[test]
fn newsletter_deferral_copy_is_in_both_mandatory_places() {
    let newsletter = widget_specs()
        .into_iter()
        .find(|s| s.kind == "newsletter")
        .expect("newsletter kind exists");
    assert!(
        newsletter.description.contains("provider"),
        "add-picker description must name the deferral"
    );
    let section_help = newsletter
        .schema
        .sections
        .first()
        .and_then(|s| s.help.as_deref())
        .unwrap_or_default();
    assert!(
        section_help.contains("not yet active"),
        "schema section help must name the deferral"
    );
}

/// Every field's widget is one of the KNOWN `ControlKind` variants. This
/// match is deliberately EXHAUSTIVE (no `_` arm): a future `ControlKind`
/// variant fails this test to COMPILE, forcing every widget schema here
/// to be reconsidered against the new control rather than silently
/// missing it.
#[test]
fn every_field_uses_a_known_control_kind() {
    for spec in widget_specs() {
        for field in spec.schema.fields() {
            match &field.widget {
                ControlKind::Text { .. }
                | ControlKind::TextArea
                | ControlKind::Toggle { .. }
                | ControlKind::Number { .. }
                | ControlKind::Select { .. }
                | ControlKind::Radio { .. }
                | ControlKind::MediaPicker
                | ControlKind::EntityRef { .. }
                | ControlKind::BlockEditor => {}
            }
        }
    }
}

/// Every schema round-trips through JSON unchanged — the same wire-shape
/// guard `ferropress-render-form`'s own settings-schema test applies,
/// proven per-kind here since each is a distinct static value.
#[test]
fn every_schema_round_trips_through_json() {
    for spec in widget_specs() {
        let wire = serde_json::to_string(&spec.schema).expect("serialize");
        let back: FormSchema = serde_json::from_str(&wire).expect("deserialize");
        assert_eq!(spec.schema, back, "{} schema must round-trip", spec.kind);
    }
}

/// `nav_menu`'s `EntityRef` names the "menu" entity — the resolve side
/// (wiring it into `resolve_entity_options`) is a later slice's job, but
/// the schema declaration is this slice's, and a typo here would silently
/// break that later wiring.
#[test]
fn nav_menu_references_the_menu_entity() {
    let nav_menu = widget_specs()
        .into_iter()
        .find(|s| s.kind == "nav_menu")
        .expect("nav_menu kind exists");
    let field = nav_menu.schema.field("menu").expect("menu field exists");
    assert_eq!(
        field.widget,
        ControlKind::EntityRef {
            entity: "menu".to_owned(),
        }
    );
}

/// `defaults()` covers every declared key — the same drift guard
/// `ferropress-render-form`'s settings-schema test applies, per kind.
#[test]
fn defaults_cover_every_declared_key() {
    for spec in widget_specs() {
        let defaults = spec.schema.defaults();
        for field in spec.schema.fields() {
            assert!(
                defaults.contains_key(&field.key),
                "{}: default missing for {}",
                spec.kind,
                field.key
            );
        }
    }
}
