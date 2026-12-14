//! The option lists behind the admin's rinch `Select`s (post Status, page Parent and
//! Template, term Parent, menu location). Each is a pure function of the loaded data,
//! so it is tested here without a DOM.
//!
//! The `Select` itself marks the current value (its `value_fn`), so these lists only
//! have to *contain* it: wherever the stored value can fall outside the candidates —
//! a parent outside an author-scoped page list, a stale list, a menu binding to a
//! menu since removed — the stored value is appended as its own labelled option.
//! Otherwise the control would show nothing selected and misreport the real value.

use std::collections::HashSet;

use rinch::prelude::SelectOption;

use super::api;

/// The option value for an optional id: the id as a string, or `""` for none.
pub(super) fn opt_value(id: Option<u64>) -> String {
    id.map(|x| x.to_string()).unwrap_or_default()
}

/// The id an option value stands for: `""` (the "none" option) is `None`.
pub(super) fn opt_id(value: &str) -> Option<u64> {
    if value.is_empty() {
        None
    } else {
        value.parse::<u64>().ok()
    }
}

/// The label of the empty-value ("none"/"default") option, for the `Select`'s
/// `placeholder`: a `Select` shows its placeholder, not an option, while its value
/// is empty, so the placeholder must read as that option does.
pub(super) fn empty_label(opts: &[SelectOption]) -> String {
    opts.iter()
        .find(|o| o.value.is_empty())
        .map(|o| o.label.clone())
        .unwrap_or_default()
}

/// The top-level entry of a Parent picker.
fn top_level() -> SelectOption {
    SelectOption::new("", "\u{2014} None (top level) \u{2014}")
}

/// Append `current` as a "(current parent)" option when no option carries it.
fn keep_current_parent(opts: &mut Vec<SelectOption>, current: Option<u64>) {
    if let Some(pid) = current {
        let value = pid.to_string();
        if !opts.iter().any(|o| o.value == value) {
            opts.push(SelectOption::new(value, format!("#{pid} (current parent)")));
        }
    }
}

/// The post Status options, in the API's order.
pub(super) fn status_options() -> Vec<SelectOption> {
    api::STATUSES
        .iter()
        .map(|(value, label)| SelectOption::new(*value, *label))
        .collect()
}

/// The page Template options: the active theme's templates (the server already
/// includes the "Default" entry, as the empty value), plus `current` as its own
/// option when the theme doesn't offer it — a template from a theme since switched
/// away from. The server keeps such a value on save (switching back restores it), but
/// the page renders with Default meanwhile, so its label says so. Nothing is appended
/// while the list hasn't loaded, as then nothing can be told apart.
pub(super) fn template_options(
    options: &[api::TemplateOption],
    current: &str,
) -> Vec<SelectOption> {
    let mut out: Vec<SelectOption> = options
        .iter()
        .map(|o| SelectOption::new(o.value.clone(), o.label.clone()))
        .collect();
    if template_unavailable(options, current) {
        out.push(SelectOption::new(
            current,
            format!("{current} (not in this theme \u{2014} shows as Default)"),
        ));
    }
    out
}

/// The page's template is one the active theme doesn't offer, so it renders with
/// Default. False while the list hasn't loaded, and for the default itself.
pub(super) fn template_unavailable(options: &[api::TemplateOption], current: &str) -> bool {
    !current.is_empty() && !options.is_empty() && !options.iter().any(|o| o.value == current)
}

/// The page Parent options: a top-level entry first, then every page EXCEPT
/// `self_id` and its own subtree (a page can't be parented under itself or a
/// descendant — the server enforces this too), indented by depth. `self_id`'s path is
/// looked up in `pages` to exclude the subtree by path prefix; a brand-new page
/// (`None`) excludes nothing. `current` is kept representable (see the module doc).
pub(super) fn parent_options(
    pages: &[api::PageSummary],
    self_id: Option<u64>,
    current: Option<u64>,
) -> Vec<SelectOption> {
    let self_path = self_id
        .and_then(|sid| pages.iter().find(|p| p.id == sid).map(|p| p.path.clone()))
        .unwrap_or_default();
    let subtree_prefix = (!self_path.is_empty()).then(|| format!("{self_path}/"));

    let mut opts = vec![top_level()];
    for p in pages {
        if Some(p.id) == self_id {
            continue; // not itself
        }
        if let Some(prefix) = &subtree_prefix
            && (p.path == self_path || p.path.starts_with(prefix.as_str()))
        {
            continue; // not a descendant
        }
        let indent = "\u{00A0}\u{00A0}".repeat(p.depth as usize);
        let label = if p.title.trim().is_empty() {
            format!("{indent}/{}", p.path)
        } else {
            format!("{indent}{}", p.title)
        };
        opts.push(SelectOption::new(p.id.to_string(), label));
    }
    keep_current_parent(&mut opts, current);
    opts
}

/// The term editor's Parent options (SF10, Q4): a top-level entry first, then every
/// OTHER term in the taxonomy except `self_id` and its own subtree — computed by
/// walking `TermDto.parent` upward from each CANDIDATE term (mirroring the server's
/// own `is_ancestor_or_self`, `ferropress-http::admin::terms`), never a depth-ordinal
/// scan (`flatten_tree` can append an unreachable/cyclic row at depth 0 after the
/// tree, which a depth-run scan would misclassify). A brand new term (`self_id:
/// None`) excludes nothing. `current` is kept representable (see the module doc).
pub(super) fn term_parent_options(
    list: &[api::TermDto],
    self_id: Option<u64>,
    current: Option<u64>,
) -> Vec<SelectOption> {
    let mut opts = vec![top_level()];
    for t in list {
        if Some(t.id) == self_id {
            continue; // not itself
        }
        if let Some(sid) = self_id {
            // Walk UP from this candidate; if `self_id` appears, the candidate is
            // self's own descendant (or self) — excluded.
            let mut cur = Some(t.id);
            let mut seen = HashSet::new();
            let mut in_subtree = false;
            while let Some(id) = cur {
                if id == sid {
                    in_subtree = true;
                    break;
                }
                if !seen.insert(id) {
                    break; // pre-existing cycle in stored data — stop walking
                }
                cur = list.iter().find(|x| x.id == id).and_then(|x| x.parent);
            }
            if in_subtree {
                continue;
            }
        }
        let indent = "\u{00A0}\u{00A0}".repeat(t.depth);
        opts.push(SelectOption::new(
            t.id.to_string(),
            format!("{indent}{}", t.name),
        ));
    }
    keep_current_parent(&mut opts, current);
    opts
}

/// A theme location's options: "none", every menu, and — for a binding to a menu
/// that isn't in `menus` (a stranded binding) — that menu as "(current)", so "none"
/// stays a real change.
pub(super) fn location_options(
    menus: &[api::MenuSummary],
    bound: Option<&api::MenuRef>,
) -> Vec<SelectOption> {
    let mut opts = vec![SelectOption::new("", "\u{2014} none \u{2014}")];
    opts.extend(
        menus
            .iter()
            .map(|m| SelectOption::new(m.id.to_string(), m.name.clone())),
    );
    if let Some(m) = bound
        && !menus.iter().any(|x| x.id == m.id)
    {
        let label = if m.name.is_empty() {
            format!("menu #{} (current)", m.id)
        } else {
            format!("{} (current)", m.name)
        };
        opts.push(SelectOption::new(m.id.to_string(), label));
    }
    opts
}

#[cfg(test)]
mod tests {
    use super::{
        api, empty_label, location_options, opt_id, opt_value, parent_options, status_options,
        template_options, template_unavailable, term_parent_options,
    };
    use rinch::prelude::SelectOption;

    fn values(opts: &[SelectOption]) -> Vec<&str> {
        opts.iter().map(|o| o.value.as_str()).collect()
    }

    fn page(id: u64, path: &str, depth: u32) -> api::PageSummary {
        serde_json::from_value(serde_json::json!({
            "id": id, "title": format!("P{id}"), "path": path, "depth": depth,
        }))
        .expect("page fixture")
    }

    fn term(id: u64, parent: Option<u64>, depth: usize) -> api::TermDto {
        serde_json::from_value(serde_json::json!({
            "id": id, "name": format!("T{id}"), "parent": parent, "depth": depth,
        }))
        .expect("term fixture")
    }

    fn templates() -> Vec<api::TemplateOption> {
        serde_json::from_value(serde_json::json!([
            {"value": "", "label": "Default"},
            {"value": "page-wide", "label": "Full width"},
            {"value": "page-chapter", "label": "Chapter"},
        ]))
        .expect("template fixture")
    }

    #[test]
    fn template_options_list_the_theme_s_templates() {
        let opts = template_options(&templates(), "page-chapter");
        assert_eq!(values(&opts), ["", "page-wide", "page-chapter"]);
        assert!(!template_unavailable(&templates(), "page-chapter"));
        assert!(!template_unavailable(&templates(), ""));
    }

    #[test]
    fn a_template_the_theme_lacks_stays_selectable_and_says_so() {
        let opts = template_options(&templates(), "page-gallery");
        assert_eq!(
            values(&opts),
            ["", "page-wide", "page-chapter", "page-gallery"]
        );
        assert!(
            opts[3].label.contains("shows as Default"),
            "{}",
            opts[3].label
        );
        assert!(template_unavailable(&templates(), "page-gallery"));
    }

    #[test]
    fn nothing_is_flagged_before_the_list_loads() {
        assert!(template_options(&[], "page-gallery").is_empty());
        assert!(!template_unavailable(&[], "page-gallery"));
    }

    #[test]
    fn option_values_round_trip_ids() {
        assert_eq!(opt_value(None), "");
        assert_eq!(opt_value(Some(7)), "7");
        assert_eq!(opt_id(""), None);
        assert_eq!(opt_id("7"), Some(7));
    }

    #[test]
    fn the_placeholder_reads_as_the_empty_option() {
        let opts = parent_options(&[], None, None);
        assert_eq!(empty_label(&opts), "\u{2014} None (top level) \u{2014}");
        assert_eq!(empty_label(&status_options()), "");
    }

    #[test]
    fn status_options_follow_the_api_order() {
        assert_eq!(
            values(&status_options()),
            ["draft", "pending", "published", "private", "scheduled"]
        );
    }

    #[test]
    fn a_page_parent_excludes_itself_and_its_subtree() {
        let pages = [
            page(1, "a", 0),
            page(2, "a/b", 1),
            page(3, "a/b/c", 2),
            page(4, "ab", 0),
        ];
        assert_eq!(
            values(&parent_options(&pages, Some(2), None)),
            ["", "1", "4"]
        );
        // A new page excludes nothing; labels are indented by depth.
        let all = parent_options(&pages, None, None);
        assert_eq!(values(&all), ["", "1", "2", "3", "4"]);
        assert_eq!(all[2].label, "\u{00A0}\u{00A0}P2");
    }

    #[test]
    fn a_parent_outside_the_list_stays_representable() {
        let pages = [page(1, "a", 0)];
        let opts = parent_options(&pages, None, Some(9));
        assert_eq!(values(&opts), ["", "1", "9"]);
        assert_eq!(opts[2].label, "#9 (current parent)");
        // A parent already listed isn't added twice.
        assert_eq!(values(&parent_options(&pages, None, Some(1))), ["", "1"]);
    }

    #[test]
    fn a_term_parent_excludes_the_subtree_by_walking_up() {
        let list = [
            term(1, None, 0),
            term(2, Some(1), 1),
            term(3, Some(2), 2),
            term(4, None, 0),
        ];
        assert_eq!(
            values(&term_parent_options(&list, Some(2), None)),
            ["", "1", "4"]
        );
        // A cycle in stored data terminates and keeps the rest.
        let cyclic = [term(5, Some(6), 0), term(6, Some(5), 0), term(7, None, 0)];
        assert_eq!(
            values(&term_parent_options(&cyclic, Some(7), None)),
            ["", "5", "6"]
        );
        assert_eq!(
            values(&term_parent_options(&list, None, Some(9))),
            ["", "1", "2", "3", "4", "9"]
        );
    }

    #[test]
    fn a_stranded_location_binding_is_kept_as_current() {
        let menus: Vec<api::MenuSummary> =
            serde_json::from_value(serde_json::json!([{ "id": 1, "name": "Main" }]))
                .expect("menus");
        let gone: api::MenuRef =
            serde_json::from_value(serde_json::json!({ "id": 5, "name": "Old" })).expect("ref");
        let opts = location_options(&menus, Some(&gone));
        assert_eq!(values(&opts), ["", "1", "5"]);
        assert_eq!(opts[2].label, "Old (current)");
        let main: api::MenuRef =
            serde_json::from_value(serde_json::json!({ "id": 1, "name": "Main" })).expect("ref");
        assert_eq!(values(&location_options(&menus, Some(&main))), ["", "1"]);
        assert_eq!(values(&location_options(&menus, None)), ["", "1"]);
    }
}
