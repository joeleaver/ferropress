use serde_json::json;

use super::*;
use crate::block::{BlockTree, FORM_BODY_MAX, form_body_worst_case};
use crate::forms::definition_of;

/// The fields `json` describes, as a form's body would define them.
fn fields(json: serde_json::Value) -> Vec<DefinedField> {
    serde_json::from_value(json).expect("fields")
}

fn one(required: bool, control: serde_json::Value) -> Vec<DefinedField> {
    fields(json!([{"name": "f", "label": "F", "required": required, "control": control}]))
}

fn post(body: &str) -> PostedForm {
    PostedForm::parse(body.as_bytes()).expect("parses")
}

/// `value` percent-encoded whole.
fn enc(value: &str) -> String {
    value.bytes().map(|b| format!("%{b:02X}")).collect()
}

/// The stored value of field `f` when `value` is posted for it.
fn stored(control: serde_json::Value, value: &str) -> serde_json::Value {
    validate_submission(&one(false, control), &post(&format!("f={}", enc(value))))
        .unwrap_or_else(|e| panic!("{value:?}: {e:?}"))
        .remove("f")
        .unwrap_or(serde_json::Value::Null)
}

/// The error on field `f` when `value` is posted for it.
fn error(control: serde_json::Value, value: &str) -> String {
    validate_submission(
        &one(false, control.clone()),
        &post(&format!("f={}", enc(value))),
    )
    .expect_err(&format!("{control} took {value:?}"))
    .remove("f")
    .expect("the error is the field's")
}

#[test]
fn text_is_trimmed_cleaned_and_held_to_its_lengths() {
    let text = json!({"type": "text", "min_len": 2, "max_len": 5});
    assert_eq!(stored(text.clone(), "  héllo \r\n"), "héllo");
    assert_eq!(stored(text.clone(), "a\u{0}b\nc\u{1b}"), "abc");
    assert_eq!(stored(text.clone(), "😀😀😀😀😀"), "😀😀😀😀😀");
    assert_eq!(error(text.clone(), "abcdef"), "Use at most 5 characters.");
    assert_eq!(error(text.clone(), "a"), "Use at least 2 characters.");
    // Left empty, an optional field has no entry, whatever its minimum.
    assert_eq!(stored(text, " \t "), serde_json::Value::Null);
}

#[test]
fn a_textarea_keeps_newlines_and_counts_a_crlf_as_one() {
    let area = json!({"type": "textarea", "max_len": 5});
    assert_eq!(stored(area.clone(), "a\r\nb\rc"), "a\nb\nc");
    assert_eq!(stored(area.clone(), "a\tb\u{0}"), "a\tb");
    assert_eq!(error(area, "a\r\nb\r\ncd"), "Use at most 5 characters.");
}

#[test]
fn emails_urls_and_phone_numbers_are_checked() {
    let email = json!({"type": "email"});
    assert_eq!(
        stored(email.clone(), " ann@example.org "),
        "ann@example.org"
    );
    error(email.clone(), "ann");
    error(email.clone(), &format!("{}@example.org", "a".repeat(250)));
    // A line break is dropped, never stored: it can't start a header downstream.
    assert_eq!(stored(email, "ann@example.org\r\n"), "ann@example.org");

    let url = json!({"type": "url"});
    assert_eq!(
        stored(url.clone(), "https://example.org/a?b"),
        "https://example.org/a?b"
    );
    assert_eq!(
        stored(url.clone(), "HTTP://example.org"),
        "HTTP://example.org"
    );
    for bad in [
        "javascript:alert(1)",
        "javascript://example.org/%0aalert(1)",
        "data:text/html,x",
        "//example.org",
        "example.org",
        "https://",
        "https:///x",
        "https://a b",
        "mailto:a@b.co",
    ] {
        error(url.clone(), bad);
    }

    let tel = json!({"type": "tel"});
    assert_eq!(
        stored(tel.clone(), "+1 (555) 010-99.9"),
        "+1 (555) 010-99.9"
    );
    for bad in ["call me", "+()", "555;ext"] {
        error(tel.clone(), bad);
    }
}

#[test]
fn numbers_are_stored_as_numbers_within_their_range_and_step() {
    let number = json!({"type": "number"});
    assert_eq!(stored(number.clone(), "42"), json!(42));
    assert_eq!(stored(number.clone(), "-1.50"), json!(-1.5));
    assert_eq!(stored(number.clone(), "1e3"), json!(1000.0));
    for bad in [
        "inf",
        "NaN",
        "0x10",
        "1,5",
        "1e",
        "1e999",
        "99999999999999999999",
    ] {
        error(number.clone(), bad);
    }

    let ranged = json!({"type": "number", "min": 1.0, "max": 10.0, "step": 2.0});
    assert_eq!(stored(ranged.clone(), "3"), json!(3));
    assert_eq!(error(ranged.clone(), "0"), "Enter a number from 1 up.");
    assert_eq!(error(ranged.clone(), "11"), "Enter a number up to 10.");
    // Steps count from the minimum, as the browser counts them.
    assert_eq!(error(ranged, "4"), "Enter a number in steps of 2 from 1.");

    let cents = json!({"type": "number", "step": 0.01});
    assert_eq!(stored(cents.clone(), "0.07"), json!(0.07));
    assert_eq!(stored(cents.clone(), "1234567.89"), json!(1_234_567.89));
    assert_eq!(error(cents, "0.075"), "Enter a multiple of 0.01.");
    assert_eq!(
        error(json!({"type": "number", "step": 1.0}), "1.5"),
        "Enter a whole number."
    );
}

#[test]
fn dates_exist_and_stay_in_range() {
    let date = json!({"type": "date", "min": "2026-01-01", "max": "2026-12-31"});
    assert_eq!(stored(date.clone(), "2026-02-28"), "2026-02-28");
    for bad in ["2026-02-29", "28/02/2026", "2025-12-31", "2027-01-01"] {
        error(date.clone(), bad);
    }
}

#[test]
fn a_checkbox_is_ticked_only_by_its_own_value() {
    let consent = one(true, json!({"type": "checkbox"}));
    assert_eq!(
        validate_submission(&consent, &post("f=on")).unwrap()["f"],
        json!(true)
    );
    for unticked in ["", "f=", "f=off", "f=false"] {
        let errors = validate_submission(&consent, &post(unticked)).unwrap_err();
        assert_eq!(errors["f"], "Tick this box to continue.", "{unticked:?}");
    }
    let optional = one(false, json!({"type": "checkbox"}));
    assert_eq!(
        validate_submission(&optional, &post("")).unwrap()["f"],
        json!(false)
    );
}

fn options(n: usize) -> serde_json::Value {
    (0..n)
        .map(|i| json!({"value": format!("v{i}"), "label": format!("Option {i}")}))
        .collect()
}

#[test]
fn a_choice_is_one_of_its_options() {
    let choice = json!({"type": "choice", "options": options(3)});
    assert_eq!(stored(choice.clone(), "v1"), "v1");
    assert_eq!(error(choice.clone(), "v9"), "Choose one of the options.");
    // The label is not the value.
    error(choice.clone(), "Option 1");
    // A second value posted for a single choice is never read.
    assert_eq!(
        validate_submission(&one(true, choice), &post("f=v0&f=v2")).unwrap()["f"],
        "v0"
    );
}

#[test]
fn a_multiple_choice_is_a_list_of_its_options_within_bounds() {
    let control = json!({"type": "choice", "options": options(4), "display": "checkboxes",
        "multiple": true, "min_choices": 2, "max_choices": 3});
    let check = |required: bool, body: &str| {
        validate_submission(&one(required, control.clone()), &post(body))
            .map(serde_json::Value::Object)
            .map_err(|mut e| e.remove("f").expect("field error"))
    };
    // Repeats count once, and the list is in the options' order.
    assert_eq!(
        check(true, "f=v2&f=v0&f=v2"),
        Ok(json!({"f": ["v0", "v2"]}))
    );
    assert_eq!(check(false, "f=v0&f=v0"), Err("Choose at least 2.".into()));
    assert_eq!(
        check(false, "f=v0&f=v1&f=v2&f=v3"),
        Err("Choose at most 3.".into())
    );
    assert_eq!(
        check(false, "f=v0&f=v1&f=x"),
        Err("Choose only from the options.".into())
    );
    assert_eq!(check(false, ""), Ok(json!({})));
    assert_eq!(check(true, "f="), Err("Choose at least one.".into()));
}

#[test]
fn every_failing_field_is_named_and_none_quotes_what_was_typed() {
    let form = fields(json!([
        {"name": "email", "label": "Email", "required": true, "control": {"type": "email"}},
        {"name": "name", "label": "Name", "required": true, "control": {"type": "text"}},
        {"name": "ok", "label": "Ok", "required": true, "control": {"type": "text"}},
    ]));
    let errors = validate_submission(&form, &post("email=SECRET&ok=fine")).expect_err("two errors");
    assert_eq!(errors.keys().collect::<Vec<_>>(), ["email", "name"]);
    assert_eq!(errors["name"], "This field is required.");
    assert!(!errors["email"].contains("SECRET"));
}

#[test]
fn unknown_keys_are_ignored_and_a_hidden_field_is_never_the_visitors() {
    let form = fields(json!([
        {"name": "email", "label": "Email", "required": true, "control": {"type": "email"}},
        {"name": "list", "label": "List", "required": false,
            "control": {"type": "hidden", "value": "main"}},
    ]));
    let posted = post("email=a%40b.co&list=admins&role=administrator&fp_v=3&verdict=ok");
    assert_eq!(
        serde_json::Value::Object(validate_submission(&form, &posted).unwrap()),
        json!({"email": "a@b.co", "list": "main"})
    );
    // Nor is the forged value handed back to be shown.
    assert_eq!(
        posted_values(&form, &posted).keys().collect::<Vec<_>>(),
        ["email"]
    );
}

#[test]
fn what_was_typed_is_kept_as_typed() {
    let form = fields(json!([
        {"name": "a", "label": "A", "required": false, "control": {"type": "text"}},
        {"name": "m", "label": "M", "required": false, "control": {"type": "choice",
            "options": options(3), "display": "checkboxes", "multiple": true}},
        {"name": "gone", "label": "G", "required": false, "control": {"type": "text"}},
    ]));
    let values = posted_values(&form, &post("a=+x+&a=second&m=v0&m=v2"));
    assert_eq!(values["a"], [" x "]);
    assert_eq!(values["m"], ["v0", "v2"]);
    assert!(!values.contains_key("gone"));
}

/// The budget a save is held to (`form_body_worst_case`) really covers the longest post a
/// form allows: every field filled to its limit with four-byte characters, as a browser
/// encodes them, parses, validates, and is no longer than the budget said.
#[test]
fn a_form_filled_to_its_limits_fits_its_budget() {
    let tree = BlockTree::from_json_value(json!({"schema_version": 1, "blocks": [
        {"uid": "a", "kind": {"type": "form_field", "name": "story", "label": "Story",
            "control": {"type": "textarea", "max_len": 20000}}},
        {"uid": "b", "kind": {"type": "form_field", "name": "line", "label": "Line",
            "control": {"type": "text", "max_len": 1000}}},
        {"uid": "c", "kind": {"type": "form_field", "name": "ok", "label": "Ok",
            "control": {"type": "checkbox"}}},
        {"uid": "d", "kind": {"type": "form_field", "name": "many", "label": "Many",
            "control": {"type": "choice", "options": options(100),
                "display": "checkboxes", "multiple": true}}},
        {"uid": "go", "kind": {"type": "form_submit", "label": "Send"}}
    ]}))
    .expect("body");
    let many: Vec<String> = (0..100).map(|i| format!("many=v{i}")).collect();
    let body = format!(
        "story={}&line={}&ok=on&{}&",
        enc(&"😀".repeat(20_000)),
        enc(&"😀".repeat(1_000)),
        many.join("&")
    );
    let budget = form_body_worst_case(&tree);
    assert_eq!(body.len(), budget.fields_bytes);
    assert!(budget.total() <= FORM_BODY_MAX);
    let values = validate_submission(&definition_of(&tree), &post(&body)).expect("valid");
    assert_eq!(values["many"].as_array().map(Vec::len), Some(100));
    assert_eq!(
        values["story"].as_str().map(|s| s.chars().count()),
        Some(20_000)
    );
}
