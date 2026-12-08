//! What still points at a post or page by its bare object id: the check
//! [`purge`](super::purge) runs before it deletes one for good.
//!
//! ## What this check is for, and what it is not
//!
//! A permanent delete retires the entry's id
//! ([`delete_retiring_id`](ferropress_core::id_fence::delete_retiring_id)): the store
//! never gives it to a new object, even after a restart. So a reference to a deleted entry
//! can only ever resolve to nothing: a menu drops the item, the homepage falls back to the
//! latest posts, the admin and MCP answer not found. That holds by construction for every
//! reference, including one written after the delete (a menu editor that loaded its picker
//! before, an id an agent cached), so no write path has to check it.
//!
//! This check is the courtesy on top: while a menu, a setting or a widget still links to
//! the entry, the delete is refused with a list of those places, so whoever deletes it
//! doesn't leave a hole in the site's menus or homepage without knowing. It is not
//! serialized with menu and settings saves, and need not be: a link that lands between the
//! check and the delete is a broken link, never one to another entry.
//!
//! ## Where an entry's id is held as plain data
//!
//! No `@on_delete` reaches these, so each is checked:
//!
//! * a nav **menu item** whose target is the entry;
//! * a **site setting** whose form widget is an `EntityRef` of the entry's kind
//!   (Reading › Homepage). This counts even while the homepage shows the latest posts and
//!   the field is hidden: switching back to a static page would bring the value back;
//! * a **plugin setting** whose form widget is such an `EntityRef`;
//! * a **widget** whose kind's config schema has such an `EntityRef` field.
//!
//! Data a plugin keeps in its own storage, rather than in its declared settings, is outside
//! core's view and is not checked; an id held there resolves to nothing once the entry is
//! gone, like any other.
//!
//! Everything else that refers to an entry goes with it or is guarded elsewhere: its
//! comments and revisions are cascaded by the schema, a page with child pages is refused
//! by the purge itself, and the entry's own links (author, terms, featured image) are
//! deleted with its row. Theme settings hold no entity references, and blocks link to
//! content by URL, never by id.
//!
//! ## Why the purge refuses rather than clearing
//!
//! Media deletion refuses in the same way (see `admin::media_usage`). Every place above is
//! a site-structure choice made by whoever manages menus, settings, widgets or plugins,
//! and a permanent delete is open to the entry's author, who may hold none of those
//! rights: clearing the references would let an Author rewrite the site's menus and
//! homepage. Clearing also has no right answer for a menu item with sub-items (the
//! schema cascades an item's children, so deleting it would drop links to other pages)
//! or for a plugin's settings (its own data, which core shouldn't rewrite behind its
//! back). Refusing names each place, so whoever owns it decides.

use serde_json::{Map, Value as JsonValue};

use ferropress_core::LinkTarget;
use ferropress_render_form::{ControlKind, FormSchema, schema_for_settings};
use ferropress_serve::widget_specs;

use super::Kind;
use crate::AppState;
use crate::admin::AdminError;
use crate::admin::menus::{TargetingItem, items_targeting};

/// Every place that still holds the id of the entry `id` of `kind`, one human-readable
/// line each (menus, then site settings, plugin settings and widgets).
pub(super) async fn references_to(
    state: &AppState,
    kind: Kind,
    id: u64,
) -> Result<Vec<String>, AdminError> {
    let mut out = Vec::new();

    let target = if kind.noun == "page" {
        LinkTarget::Page { id }
    } else {
        LinkTarget::Post { id }
    };
    for item in items_targeting(state, &target).await? {
        out.push(describe_item(&item));
    }

    let site = schema_for_settings(&state.theme.choices());
    let values = ferropress_serve::load_values(&state.store).await?;
    for label in ref_fields_holding(&site, &values, kind.noun, id) {
        out.push(format!("Site settings \u{203a} {label}"));
    }

    for plugin in state.plugins.plugins() {
        let Some(schema) = state.plugins.settings_schema(&plugin.id) else {
            continue;
        };
        let values = crate::admin::plugins::read_plugin_values(state, &plugin.id, &schema).await?;
        for label in ref_fields_holding(&schema, &values, kind.noun, id) {
            out.push(format!("{} settings \u{203a} {label}", plugin.name));
        }
    }

    let specs = widget_specs();
    for row in crate::admin::widgets::load_widget_rows(state).await? {
        let (Some(spec), Some(config)) = (
            specs.iter().find(|s| s.kind == row.kind),
            row.config.as_object(),
        ) else {
            continue; // an unknown kind (or a malformed config) refers to nothing
        };
        for label in ref_fields_holding(&spec.schema, config, kind.noun, id) {
            let widget = if row.title.trim().is_empty() {
                spec.label.to_owned()
            } else {
                format!("{} ({})", row.title, spec.label)
            };
            out.push(format!("widget {widget} \u{203a} {label}"));
        }
    }
    Ok(out)
}

/// The 409 message for a purge refused over `refs`, naming each place.
pub(super) fn refusal(noun: &str, refs: &[String]) -> String {
    let n = refs.len();
    format!(
        "this {noun} is still linked from {n} place{s}: {list}. Remove {them} first, \
         so the site isn't left linking to a {noun} that no longer exists",
        s = if n == 1 { "" } else { "s" },
        list = refs.join("; "),
        them = if n == 1 { "that link" } else { "those links" },
    )
}

fn describe_item(item: &TargetingItem) -> String {
    let label = if item.label.trim().is_empty() {
        "an item".to_owned()
    } else {
        format!("item {:?}", item.label)
    };
    if item.menu.is_empty() {
        format!("{label} that belongs to no menu")
    } else {
        format!("menu {:?} \u{203a} {label}", item.menu)
    }
}

/// The section › label of each `EntityRef` field of `schema` that names `entity` and whose
/// value in `values` is `id`. The entity name is matched without regard to case, so a
/// plugin declaring `"Page"` is caught as well as core's `"page"`.
fn ref_fields_holding(
    schema: &FormSchema,
    values: &Map<String, JsonValue>,
    entity: &str,
    id: u64,
) -> Vec<String> {
    schema
        .sections
        .iter()
        .flat_map(|section| section.fields.iter().map(move |f| (section, f)))
        .filter(|(_, f)| {
            matches!(&f.widget, ControlKind::EntityRef { entity: e } if e.eq_ignore_ascii_case(entity))
        })
        .filter(|(_, f)| values.get(&f.key).and_then(JsonValue::as_u64) == Some(id))
        .map(|(section, f)| format!("{} \u{203a} {}", section.title, f.label))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use ferropress_render_form::{Field, FormSection};

    fn entity_field(key: &str, label: &str, entity: &str) -> Field {
        Field {
            key: key.to_owned(),
            label: label.to_owned(),
            help: None,
            default: JsonValue::Null,
            widget: ControlKind::EntityRef {
                entity: entity.to_owned(),
            },
            visible_when: None,
        }
    }

    fn schema() -> FormSchema {
        FormSchema {
            sections: vec![FormSection {
                id: "s".to_owned(),
                title: "Links".to_owned(),
                help: None,
                fields: vec![
                    entity_field("landing", "Landing page", "Page"),
                    entity_field("featured", "Featured post", "post"),
                    entity_field("nav", "Menu", "menu"),
                ],
            }],
        }
    }

    #[test]
    fn only_entity_refs_of_the_kind_holding_the_id_count() {
        let values: Map<String, JsonValue> = serde_json::from_value(serde_json::json!({
            "landing": 7, "featured": 7, "nav": 7
        }))
        .unwrap();
        assert_eq!(
            ref_fields_holding(&schema(), &values, "page", 7),
            vec!["Links \u{203a} Landing page"]
        );
        assert_eq!(
            ref_fields_holding(&schema(), &values, "post", 7),
            vec!["Links \u{203a} Featured post"]
        );
        assert!(ref_fields_holding(&schema(), &values, "page", 8).is_empty());
    }

    #[test]
    fn site_settings_homepage_is_an_entity_ref_to_a_page() {
        let site = schema_for_settings(&[]);
        let values: Map<String, JsonValue> = serde_json::from_value(serde_json::json!({
            "reading.show_on_front": "posts", "reading.page_on_front": 3
        }))
        .unwrap();
        let hits = ref_fields_holding(&site, &values, "page", 3);
        assert_eq!(hits.len(), 1, "{hits:?}");
        assert!(hits[0].ends_with("\u{203a} Homepage"), "{hits:?}");
    }

    #[test]
    fn the_refusal_names_every_place() {
        let one = refusal(
            "page",
            &["Site settings \u{203a} Reading \u{203a} Homepage".to_owned()],
        );
        assert!(
            one.starts_with("this page is still linked from 1 place: Site settings"),
            "{one}"
        );
        assert!(one.contains("Remove that link first"), "{one}");
        let two = refusal(
            "post",
            &[
                describe_item(&TargetingItem {
                    menu: "Main".to_owned(),
                    label: "News".to_owned(),
                }),
                describe_item(&TargetingItem {
                    menu: String::new(),
                    label: String::new(),
                }),
            ],
        );
        assert!(
            two.contains(
                "2 places: menu \"Main\" \u{203a} item \"News\"; an item that belongs to no menu"
            ),
            "{two}"
        );
        assert!(two.contains("Remove those links first"), "{two}");
    }
}
