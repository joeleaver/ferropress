//! The option lists for the form's two `Select` widgets (`Select`, `EntityRef`),
//! built as plain data so they are tested without a DOM.
//!
//! A rinch `Select` marks the current value through its `value_fn`, and shows its
//! `placeholder` while that value is empty, so a list only has to *contain* the
//! stored value: one no longer among the candidates (a choice a schema revision
//! dropped, a page since unpublished) is appended as its own labelled option, so the
//! control shows the real value rather than nothing.

use ferropress_render_form::{Choice, EntityOption};
use rinch::prelude::SelectOption;

/// A `Select` field's options: the schema's choices in order, plus `current` as
/// "(unavailable)" when no choice carries it.
pub(crate) fn choice_options(choices: Vec<Choice>, current: &str) -> Vec<SelectOption> {
    let present = choices.iter().any(|c| c.value == current);
    let mut opts: Vec<SelectOption> = choices
        .into_iter()
        .map(|c| SelectOption::new(c.value, c.label))
        .collect();
    if !current.is_empty() && !present {
        opts.push(SelectOption::new(
            current,
            format!("{current} (unavailable)"),
        ));
    }
    opts
}

/// The empty option's label of an `EntityRef` for `entity` ("— Select a page —"),
/// which is also its `Select`'s placeholder.
pub(crate) fn entity_none_label(entity: &str) -> String {
    format!("\u{2014} Select a {entity} \u{2014}")
}

/// An `EntityRef` field's options: an empty "none" entry, each candidate, and — if
/// the stored id is no longer a candidate — that id itself.
///
/// The display noun is `entity`'s own value, which reads naturally for both entities
/// today ("page", "menu"); a future entity whose id doesn't (an abbreviation) would
/// need a real mapping here. "page" keeps its exact reason, "not published" — a
/// page's publish state is real, and that IS what a page unpublished since this was
/// saved looks like. Every other entity gets an entity-neutral "unavailable": a
/// menu, for one, has no publish state (see `resolve_entity_options` in
/// `setting_refs.rs`), so "(not published)" would be a wrong reason.
pub(crate) fn entity_options(
    entity: &str,
    candidates: &[EntityOption],
    current: Option<u64>,
) -> Vec<SelectOption> {
    let mut opts = Vec::with_capacity(candidates.len() + 2);
    opts.push(SelectOption::new("", entity_none_label(entity)));
    opts.extend(
        candidates
            .iter()
            .map(|o| SelectOption::new(o.id.to_string(), o.label.clone())),
    );
    if let Some(id) = current
        && !candidates.iter().any(|o| o.id == id)
    {
        let reason = if entity == "page" {
            "not published"
        } else {
            "unavailable"
        };
        let mut chars = entity.chars();
        let noun = match chars.next() {
            Some(c) => c.to_uppercase().collect::<String>() + chars.as_str(),
            None => String::new(),
        };
        opts.push(SelectOption::new(
            id.to_string(),
            format!("{noun} #{id} ({reason})"),
        ));
    }
    opts
}

/// The stored value an `EntityRef` option stands for: the empty option is null; a
/// malformed value can't come from our own options, but would also be null.
pub(crate) fn entity_value(option: &str) -> serde_json::Value {
    option
        .parse::<u64>()
        .ok()
        .map(serde_json::Value::from)
        .unwrap_or(serde_json::Value::Null)
}

#[cfg(test)]
mod tests {
    use super::{choice_options, entity_none_label, entity_options, entity_value};
    use ferropress_render_form::{Choice, EntityOption};
    use serde_json::Value;

    fn choice(v: &str) -> Choice {
        Choice {
            value: v.to_owned(),
            label: v.to_uppercase(),
        }
    }

    fn values(opts: &[rinch::prelude::SelectOption]) -> Vec<&str> {
        opts.iter().map(|o| o.value.as_str()).collect()
    }

    #[test]
    fn a_dropped_choice_stays_representable() {
        let opts = choice_options(vec![choice("a"), choice("b")], "z");
        assert_eq!(values(&opts), ["a", "b", "z"]);
        assert_eq!(opts[2].label, "z (unavailable)");
        assert_eq!(values(&choice_options(vec![choice("a")], "a")), ["a"]);
        assert_eq!(values(&choice_options(vec![choice("a")], "")), ["a"]);
    }

    #[test]
    fn entity_options_lead_with_none_and_keep_a_missing_id() {
        let cands = [EntityOption {
            id: 3,
            label: "About".to_owned(),
        }];
        let opts = entity_options("page", &cands, Some(9));
        assert_eq!(values(&opts), ["", "3", "9"]);
        assert_eq!(opts[0].label, entity_none_label("page"));
        assert_eq!(opts[2].label, "Page #9 (not published)");
        let menu = entity_options("menu", &[], Some(4));
        assert_eq!(menu[1].label, "Menu #4 (unavailable)");
        assert_eq!(values(&entity_options("page", &cands, Some(3))), ["", "3"]);
    }

    #[test]
    fn an_entity_option_maps_back_to_an_id_or_null() {
        assert_eq!(entity_value("7"), Value::from(7u64));
        assert_eq!(entity_value(""), Value::Null);
        assert_eq!(entity_value("x"), Value::Null);
    }
}
