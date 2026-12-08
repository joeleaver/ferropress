//! The Appearance screen's model, in plain Rust (host-tested): which theme options hold
//! a value the owner saved and which show the theme's default, which have an edit not yet
//! saved, what a Save sends, what the form holds after a reset, and the words the
//! per-option line and its Reset button use.
//!
//! "Saved" comes from the server's `saved` list (see `ThemeSettingsDto`), never from
//! comparing a value with the default: an owner can save the default value on purpose,
//! and a stored value the theme no longer allows shows the default but is not saved.

use serde_json::{Map, Value};

use ferropress_render_form::{ControlKind, Field};

/// Whether two form values are the same, as the form edits them. JSON keeps `40` and
/// `40.0` apart, but a number field writes back a float for the integer the server sent,
/// so a float compares by value; two whole numbers compare exactly (past 2^53 distinct
/// integers share an `f64`). Arrays and objects compare member by member.
pub(super) fn same_value(a: &Value, b: &Value) -> bool {
    match (a, b) {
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

/// The options whose value in `current` differs from `baseline` (the values last read
/// from the server): the unsaved edits. A theme Save sends only these, so an option the
/// owner never touched stays at the theme's default instead of being saved as it.
pub(super) fn edits(
    baseline: &Map<String, Value>,
    current: &Map<String, Value>,
) -> Map<String, Value> {
    current
        .iter()
        .filter(|(key, value)| !same_value(baseline.get(*key).unwrap_or(&Value::Null), value))
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect()
}

/// One option's state, as its line under the field shows it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct OptionState {
    /// The server lists it in `saved`: the owner's value, which Reset removes.
    pub(super) saved: bool,
    /// The form holds an edit to it that has not been saved.
    pub(super) edited: bool,
}

/// The state of option `key`: saved per the server's `saved` list, edited when the live
/// `current` value differs from the `baseline` the server last sent.
pub(super) fn option_state(
    key: &str,
    saved: &[String],
    baseline: &Map<String, Value>,
    current: &Value,
) -> OptionState {
    OptionState {
        saved: saved.iter().any(|k| k == key),
        edited: !same_value(baseline.get(key).unwrap_or(&Value::Null), current),
    }
}

/// The form's values after option `reset_key` was reset: the server's fresh `server`
/// values (the reset option back at its default), with every other unsaved edit kept, so
/// a reset never throws away work on other fields. An edit to the reset option itself is
/// dropped; its Reset button says so before it is pressed.
pub(super) fn after_reset(
    server: Map<String, Value>,
    baseline: &Map<String, Value>,
    current: &Map<String, Value>,
    reset_key: &str,
) -> Map<String, Value> {
    let mut out = server;
    for (key, value) in edits(baseline, current) {
        if key != reset_key && out.contains_key(&key) {
            out.insert(key, value);
        }
    }
    out
}

/// The longest default text shown before it is cut with an ellipsis.
const DEFAULT_TEXT_MAX: usize = 40;

/// The theme's default for `field`, in the words the form shows it: a choice's label, a
/// switch's On/Off, a number with its unit, a short text quoted as typed.
pub(super) fn describe_default(field: &Field) -> String {
    let value = &field.default;
    match &field.widget {
        ControlKind::Toggle { .. } => if value == &Value::Bool(true) {
            "On"
        } else {
            "Off"
        }
        .to_owned(),
        ControlKind::Select { options } | ControlKind::Radio { options } => match value.as_str() {
            Some(v) => options
                .iter()
                .find(|c| c.value == v)
                .map_or_else(|| v.to_owned(), |c| c.label.clone()),
            None => "None".to_owned(),
        },
        ControlKind::Number { unit, .. } => match value.as_f64() {
            Some(n) => {
                let n = number_text(n);
                match unit.as_deref() {
                    Some(u) if !u.is_empty() => format!("{n} {u}"),
                    _ => n,
                }
            }
            None => "None".to_owned(),
        },
        ControlKind::Text { .. } | ControlKind::TextArea => match value.as_str() {
            Some("") | None => "Empty".to_owned(),
            Some(text) => shorten(text),
        },
        // An id-valued default names an object the theme picked; the form can't name it.
        ControlKind::MediaPicker | ControlKind::EntityRef { .. } | ControlKind::BlockEditor => {
            if value.is_null() {
                "None"
            } else {
                "Set by the theme"
            }
            .to_owned()
        }
    }
}

/// `n` without a trailing `.0` when it is whole.
fn number_text(n: f64) -> String {
    if n.fract() == 0.0 && n.abs() < 1e15 {
        format!("{}", n as i64)
    } else {
        n.to_string()
    }
}

/// `text` on one line, cut to [`DEFAULT_TEXT_MAX`] characters with an ellipsis.
fn shorten(text: &str) -> String {
    let one_line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if one_line.chars().count() <= DEFAULT_TEXT_MAX {
        one_line
    } else {
        let cut: String = one_line.chars().take(DEFAULT_TEXT_MAX - 1).collect();
        format!("{}\u{2026}", cut.trim_end())
    }
}

/// The Reset button's visible text: it says when the option's unsaved edit goes too.
pub(super) fn reset_text(edited: bool) -> &'static str {
    if edited {
        "Reset to default and discard edit"
    } else {
        "Reset to default"
    }
}

/// The Reset button's accessible name: its visible text first (so a voice-control user
/// can say what they see; WCAG 2.5.3), then the option and its default.
pub(super) fn reset_name(label: &str, default: &str, edited: bool) -> String {
    format!("{}: {label}, default {default}", reset_text(edited))
}

/// What the screen announces once a reset has landed.
pub(super) fn reset_done(label: &str, default: &str) -> String {
    format!("{label} is back to its default, {default}.")
}

#[cfg(test)]
mod tests {
    use super::*;
    use ferropress_render_form::Choice;
    use serde_json::json;

    fn map(v: Value) -> Map<String, Value> {
        v.as_object().unwrap().clone()
    }

    fn field(widget: ControlKind, default: Value) -> Field {
        Field {
            key: "k".to_owned(),
            label: "K".to_owned(),
            default,
            widget,
            ..Field::default()
        }
    }

    #[test]
    fn saved_comes_from_the_servers_list_not_from_the_value() {
        let baseline = map(json!({ "layout": "narrow", "posts": 2 }));
        // Saved, though its value equals the default: the owner chose it.
        let saved = ["layout".to_owned()];
        assert_eq!(
            option_state("layout", &saved, &baseline, &json!("narrow")),
            OptionState {
                saved: true,
                edited: false
            }
        );
        // Not listed: the theme's default, whatever its value.
        assert_eq!(
            option_state("posts", &saved, &baseline, &json!(2)),
            OptionState {
                saved: false,
                edited: false
            }
        );
    }

    #[test]
    fn an_edit_is_a_value_that_differs_from_what_the_server_sent() {
        let baseline = map(json!({ "posts": 2, "layout": "narrow" }));
        let saved = ["posts".to_owned()];
        assert_eq!(
            option_state("posts", &saved, &baseline, &json!(5)),
            OptionState {
                saved: true,
                edited: true
            }
        );
        // A typed "2" (2.0) is the same number as the server's 2: no edit.
        assert!(!option_state("posts", &saved, &baseline, &json!(2.0)).edited);
        assert!(option_state("layout", &saved, &baseline, &json!("wide")).edited);
    }

    #[test]
    fn save_sends_only_the_edited_options() {
        let baseline = map(json!({ "posts": 2, "layout": "narrow", "dates": true }));
        let current = map(json!({ "posts": 2.0, "layout": "wide", "dates": true }));
        assert_eq!(edits(&baseline, &current), map(json!({ "layout": "wide" })));
        assert!(edits(&baseline, &baseline).is_empty());
    }

    #[test]
    fn a_reset_keeps_other_edits_and_drops_its_own() {
        let baseline = map(json!({ "posts": 5, "layout": "wide", "dates": true }));
        // Edits pending on all three; `posts` is the one reset.
        let current = map(json!({ "posts": 7, "layout": "narrow", "dates": false }));
        // The server's answer: `posts` back to its default, the others as stored.
        let server = map(json!({ "posts": 2, "layout": "wide", "dates": true }));
        assert_eq!(
            after_reset(server, &baseline, &current, "posts"),
            map(json!({ "posts": 2, "layout": "narrow", "dates": false }))
        );
    }

    #[test]
    fn a_reset_does_not_bring_back_an_option_the_server_dropped() {
        let baseline = map(json!({ "posts": 5, "gone": 1 }));
        let current = map(json!({ "posts": 5, "gone": 3 }));
        let server = map(json!({ "posts": 2 }));
        assert_eq!(
            after_reset(server, &baseline, &current, "posts"),
            map(json!({ "posts": 2 }))
        );
    }

    #[test]
    fn defaults_read_as_the_form_shows_them() {
        let choices = vec![
            Choice {
                value: "narrow".to_owned(),
                label: "Narrow column".to_owned(),
            },
            Choice {
                value: "wide".to_owned(),
                label: "Wide".to_owned(),
            },
        ];
        assert_eq!(
            describe_default(&field(
                ControlKind::Select {
                    options: choices.clone()
                },
                json!("narrow")
            )),
            "Narrow column"
        );
        assert_eq!(
            describe_default(&field(
                ControlKind::Radio { options: choices },
                json!("gone")
            )),
            "gone"
        );
        assert_eq!(
            describe_default(&field(ControlKind::Toggle { text: None }, json!(true))),
            "On"
        );
        assert_eq!(
            describe_default(&field(ControlKind::Toggle { text: None }, json!(false))),
            "Off"
        );
        let number = |unit: Option<&str>| ControlKind::Number {
            min: None,
            max: None,
            step: None,
            unit: unit.map(str::to_owned),
        };
        assert_eq!(describe_default(&field(number(None), json!(2))), "2");
        assert_eq!(
            describe_default(&field(number(Some("px")), json!(1.5))),
            "1.5 px"
        );
        assert_eq!(
            describe_default(&field(ControlKind::TextArea, json!(""))),
            "Empty"
        );
        assert_eq!(
            describe_default(&field(
                ControlKind::Text {
                    format: Default::default()
                },
                json!("Hello  there")
            )),
            "Hello there"
        );
        let long = "a".repeat(60);
        let shown = describe_default(&field(ControlKind::TextArea, json!(long)));
        assert_eq!(shown.chars().count(), DEFAULT_TEXT_MAX);
        assert!(shown.ends_with('\u{2026}'));
        assert_eq!(
            describe_default(&field(ControlKind::MediaPicker, Value::Null)),
            "None"
        );
    }

    #[test]
    fn the_reset_button_names_its_option_and_any_edit_it_drops() {
        assert_eq!(reset_text(false), "Reset to default");
        assert_eq!(
            reset_name("Layout", "Narrow", false),
            "Reset to default: Layout, default Narrow"
        );
        assert_eq!(reset_text(true), "Reset to default and discard edit");
        assert_eq!(
            reset_name("Layout", "Narrow", true),
            "Reset to default and discard edit: Layout, default Narrow"
        );
        assert_eq!(
            reset_done("Layout", "Narrow"),
            "Layout is back to its default, Narrow."
        );
    }
}
