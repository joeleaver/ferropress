//! A loaded settings form, bound to the endpoint it was loaded from.
//!
//! The screen switches target (site, a plugin, the theme) before the new form arrives,
//! so "the target on screen" and "the form on screen" are briefly different things. A
//! Save therefore never reads the target signal to choose where to write: it writes the
//! form's values to the endpoint captured with that form ([`BoundForm::endpoint`]), and
//! only when the screen is `Ready` for that same endpoint ([`save_request`]). Values
//! loaded for one endpoint can never be sent to another (issue #92).

use ferropress_form_view::FormValues;
use serde_json::{Map, Value};

use super::super::Load;
use super::SettingsTarget;

/// Which endpoint a settings form is read from and written to.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Endpoint {
    Site,
    Plugin(String),
    /// The active theme's options (the server decides which theme is active).
    Theme,
}

impl Endpoint {
    /// The endpoint `target` reads and writes. A theme's label is display only.
    pub(super) fn of(target: &SettingsTarget) -> Self {
        match target {
            SettingsTarget::Site => Endpoint::Site,
            SettingsTarget::Plugin { id, .. } => Endpoint::Plugin(id.clone()),
            SettingsTarget::Theme { .. } => Endpoint::Theme,
        }
    }
}

/// A form as loaded: the live values the inputs write, the values the server sent
/// (what a theme Save diffs against), and the endpoint both came from.
#[derive(Clone)]
pub(super) struct BoundForm {
    pub(super) endpoint: Endpoint,
    pub(super) values: FormValues,
    pub(super) baseline: Map<String, Value>,
}

impl BoundForm {
    /// Bind the server's `values` for `endpoint`: the live form starts as them.
    pub(super) fn new(endpoint: Endpoint, values: Map<String, Value>) -> Self {
        Self::with_edits(endpoint, values.clone(), values)
    }

    /// Bind the server's `baseline` for `endpoint`, with the live form holding `live`
    /// (the server's values with the owner's unsaved edits kept, after a theme Reset).
    pub(super) fn with_edits(
        endpoint: Endpoint,
        baseline: Map<String, Value>,
        live: Map<String, Value>,
    ) -> Self {
        BoundForm {
            endpoint,
            values: FormValues::new(live),
            baseline,
        }
    }

    /// Whether the live form differs from what the server sent: there is something
    /// to save. An edit typed back to its loaded value is not a change.
    pub(super) fn is_dirty(&self) -> bool {
        let live = self.values.snapshot();
        live.len() != self.baseline.len()
            || live
                .iter()
                .any(|(k, v)| self.baseline.get(k).is_none_or(|b| !same_value(v, b)))
    }
}

/// Whether two form values say the same thing. JSON keeps `40` and `40.0` apart,
/// but a number field writes back a float for the integer the server sent, so
/// numbers compare by value; everything else compares as JSON does.
fn same_value(a: &Value, b: &Value) -> bool {
    match (a, b) {
        // Two whole numbers compare exactly; only a float compares by value.
        (Value::Number(x), Value::Number(y)) => {
            x == y || ((x.is_f64() || y.is_f64()) && x.as_f64() == y.as_f64())
        }
        (Value::Array(x), Value::Array(y)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(x, y)| same_value(x, y))
        }
        (Value::Object(x), Value::Object(y)) => {
            x.len() == y.len()
                && x.iter()
                    .all(|(k, v)| y.get(k).is_some_and(|w| same_value(v, w)))
        }
        _ => a == b,
    }
}

/// A Save to send: the form's current values and the endpoint they were loaded from.
#[derive(Debug, PartialEq)]
pub(super) struct SaveRequest {
    pub(super) endpoint: Endpoint,
    pub(super) values: Map<String, Value>,
    pub(super) baseline: Map<String, Value>,
}

/// Whether the form on screen may be saved: it has loaded (`Ready`) and it belongs
/// to the target on screen.
pub(super) fn can_save(load: Load, on_screen: &SettingsTarget, form: Option<&BoundForm>) -> bool {
    matches!(load, Load::Ready) && form.is_some_and(|f| f.endpoint == Endpoint::of(on_screen))
}

/// Whether a theme option may be reset now: Save could run, on the theme's own form.
pub(super) fn can_reset(load: Load, on_screen: &SettingsTarget, form: Option<&BoundForm>) -> bool {
    can_save(load, on_screen, form) && form.is_some_and(|f| f.endpoint == Endpoint::Theme)
}

/// What a Save pressed now sends, or `None` when it must do nothing: while a form
/// loads, after a load failed, or when the form showing isn't the target's.
pub(super) fn save_request(
    load: Load,
    on_screen: &SettingsTarget,
    form: Option<&BoundForm>,
) -> Option<SaveRequest> {
    if !can_save(load, on_screen, form) {
        return None;
    }
    form.map(|f| SaveRequest {
        endpoint: f.endpoint.clone(),
        values: f.values.snapshot(),
        baseline: f.baseline.clone(),
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn map(v: Value) -> Map<String, Value> {
        v.as_object().cloned().unwrap()
    }

    fn plugin(id: &str) -> SettingsTarget {
        SettingsTarget::Plugin {
            id: id.to_owned(),
            name: "Plugin".to_owned(),
        }
    }

    fn site_form() -> BoundForm {
        BoundForm::new(Endpoint::Site, map(json!({ "title": "My site" })))
    }

    // Issue #92: Site settings were loaded and edited, then the owner opened a plugin's
    // config. The target already says the plugin while its form is in flight; a Save
    // pressed then must send nothing, and above all not the Site values to the plugin.
    #[test]
    fn a_save_while_switching_to_a_plugin_sends_nothing() {
        let form = site_form();
        form.values.set("title", json!("Edited"));
        assert_eq!(
            save_request(Load::Loading, &plugin("seo"), Some(&form)),
            None
        );
        // Even were the screen marked ready, the Site form never goes to the plugin.
        assert_eq!(save_request(Load::Ready, &plugin("seo"), Some(&form)), None);
        assert!(!can_save(Load::Ready, &plugin("seo"), Some(&form)));
    }

    #[test]
    fn a_ready_form_saves_its_own_values_to_its_own_endpoint() {
        let form = BoundForm::new(Endpoint::Plugin("seo".into()), map(json!({ "a": 1 })));
        form.values.set("a", json!(2));
        let req = save_request(Load::Ready, &plugin("seo"), Some(&form)).unwrap();
        assert_eq!(req.endpoint, Endpoint::Plugin("seo".into()));
        assert_eq!(req.values, map(json!({ "a": 2 })));
        assert_eq!(req.baseline, map(json!({ "a": 1 })));
    }

    #[test]
    fn one_plugins_form_never_goes_to_another_plugin() {
        let form = BoundForm::new(Endpoint::Plugin("seo".into()), Map::new());
        assert_eq!(
            save_request(Load::Ready, &plugin("feeds"), Some(&form)),
            None
        );
    }

    #[test]
    fn save_is_disabled_while_loading_after_an_error_and_with_no_form() {
        let form = site_form();
        let site = SettingsTarget::Site;
        assert!(!can_save(Load::Loading, &site, Some(&form)));
        assert!(!can_save(Load::Error, &site, Some(&form)));
        assert!(!can_save(Load::Ready, &site, None));
        assert!(can_save(Load::Ready, &site, Some(&form)));
        assert_eq!(save_request(Load::Loading, &site, Some(&form)), None);
        assert_eq!(save_request(Load::Error, &site, Some(&form)), None);
    }

    #[test]
    fn reset_runs_only_on_the_loaded_theme_form() {
        let theme = SettingsTarget::Theme {
            label: String::new(),
        };
        let form = BoundForm::new(Endpoint::Theme, Map::new());
        assert!(can_reset(Load::Ready, &theme, Some(&form)));
        assert!(!can_reset(Load::Loading, &theme, Some(&form)));
        assert!(!can_reset(Load::Ready, &theme, None));
        assert!(!can_reset(
            Load::Ready,
            &SettingsTarget::Site,
            Some(&site_form())
        ));
    }

    #[test]
    fn a_form_is_dirty_only_while_it_differs_from_what_was_loaded() {
        let form = site_form();
        assert!(!form.is_dirty());
        form.values.set("title", json!("Edited"));
        assert!(form.is_dirty());
        form.values.set("title", json!("My site"));
        assert!(!form.is_dirty(), "typed back to the loaded value");
    }

    #[test]
    fn a_number_typed_back_as_a_float_is_not_a_change() {
        let form = BoundForm::with_edits(
            Endpoint::Theme,
            map(json!({ "width": 40, "sizes": [1, 2] })),
            map(json!({ "width": 40, "sizes": [1, 2] })),
        );
        form.values.set("width", json!(40.0));
        form.values.set("sizes", json!([1.0, 2.0]));
        assert!(!form.is_dirty());
        form.values.set("width", json!(40.5));
        assert!(form.is_dirty());
    }

    #[test]
    fn whole_numbers_past_float_precision_still_differ() {
        let big = 9_007_199_254_740_993_i64; // 2^53 + 1: the same f64 as 2^53
        let form = BoundForm::with_edits(
            Endpoint::Theme,
            map(json!({ "n": big })),
            map(json!({ "n": big - 1 })),
        );
        assert!(form.is_dirty());
    }

    #[test]
    fn a_theme_form_rebound_with_kept_edits_is_dirty() {
        let form = BoundForm::with_edits(
            Endpoint::Theme,
            map(json!({ "accent": "red", "width": 40 })),
            map(json!({ "accent": "blue", "width": 40 })),
        );
        assert!(form.is_dirty());
    }

    #[test]
    fn the_theme_label_arriving_does_not_unbind_the_theme_form() {
        let form = BoundForm::new(Endpoint::Theme, Map::new());
        let named = SettingsTarget::Theme {
            label: "Fell".to_owned(),
        };
        assert!(can_save(Load::Ready, &named, Some(&form)));
        assert!(!can_save(Load::Ready, &SettingsTarget::Site, Some(&form)));
    }
}
