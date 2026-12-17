//! Checking a form post against the form's definition (`docs/design/forms.md`, 1.2 and
//! 2.2, step 6).
//!
//! The definition decides everything: only the fields it names are read from the post, and
//! each value is cleaned ([`clean`]), checked against its control's rules, and stored in
//! the control's own shape. What else was posted is ignored, and a `hidden` field gets the
//! value its author set whatever was posted for it.
//!
//! Every message is the server's own words: none quotes what the visitor typed.

use std::collections::BTreeMap;

use serde_json::{Map, Number, Value as Json};

use super::{DefinedField, PostedForm};
use crate::block::{ChoiceOption, FieldControl, is_iso_date};
use crate::email::looks_like_email;

/// What a ticked checkbox posts. Anything else is not a tick: a consent box is recorded as
/// ticked only when the page's own checkbox was.
pub const CHECKBOX_TICKED: &str = "on";

const REQUIRED: &str = "This field is required.";

/// Check `posted` against `fields`. `Ok` holds the values to store, by field name: text,
/// email, URL, telephone and date as strings (a date `YYYY-MM-DD`), a number as a JSON
/// number, a checkbox as `true` or `false`, a choice as its option's value, or an array of
/// them when several may be chosen. A field left empty has no entry. `Err` holds one
/// message per field that failed.
pub fn validate_submission(
    fields: &[DefinedField],
    posted: &PostedForm,
) -> Result<Map<String, Json>, BTreeMap<String, String>> {
    let mut values = Map::new();
    let mut errors = BTreeMap::new();
    for field in fields {
        match check(field, posted) {
            Ok(Some(value)) => {
                values.insert(field.name.clone(), value);
            }
            Ok(None) => {}
            Err(message) => {
                errors.insert(field.name.clone(), message);
            }
        }
    }
    if errors.is_empty() {
        Ok(values)
    } else {
        Err(errors)
    }
}

/// What the visitor typed for each of `fields`, as they typed it, to show the form again
/// with. `hidden` fields, which no page renders, are left out, as is every key that isn't
/// a field.
pub fn posted_values(
    fields: &[DefinedField],
    posted: &PostedForm,
) -> BTreeMap<String, Vec<String>> {
    fields
        .iter()
        .filter_map(|field| {
            let values: Vec<String> = match &field.control {
                FieldControl::Hidden { .. } => return None,
                FieldControl::Choice { multiple: true, .. } => {
                    posted.all(&field.name).map(str::to_owned).collect()
                }
                _ => posted
                    .first(&field.name)
                    .map(str::to_owned)
                    .into_iter()
                    .collect(),
            };
            (!values.is_empty()).then(|| (field.name.clone(), values))
        })
        .collect()
}

/// `field`'s value to store (`None`: left empty), or what is wrong with it.
fn check(field: &DefinedField, posted: &PostedForm) -> Result<Option<Json>, String> {
    let name = field.name.as_str();
    match &field.control {
        FieldControl::Hidden { value } => return Ok(Some(Json::String(value.clone()))),
        FieldControl::Checkbox {} => {
            let ticked = posted.first(name) == Some(CHECKBOX_TICKED);
            return if field.required && !ticked {
                Err("Tick this box to continue.".to_owned())
            } else {
                Ok(Some(Json::Bool(ticked)))
            };
        }
        FieldControl::Choice {
            options,
            multiple: true,
            min_choices,
            max_choices,
            ..
        } => {
            return several(field.required, options, *min_choices, *max_choices, || {
                posted.all(name)
            });
        }
        _ => {}
    }

    let multiline = matches!(field.control, FieldControl::Textarea { .. });
    let value = clean(posted.first(name).unwrap_or(""), multiline);
    if value.is_empty() {
        return if field.required {
            Err(REQUIRED.to_owned())
        } else {
            Ok(None)
        };
    }
    if let Some(max) = field.control.max_chars()
        && value.chars().count() > max as usize
    {
        return Err(format!("Use at most {}.", characters(max)));
    }
    match &field.control {
        FieldControl::Text { min_len, .. } | FieldControl::Textarea { min_len, .. } => {
            if let Some(min) = min_len
                && value.chars().count() < *min as usize
            {
                return Err(format!("Use at least {}.", characters(*min)));
            }
        }
        FieldControl::Email { .. } => {
            if !looks_like_email(&value) {
                return Err("Enter an email address, like name@example.com.".to_owned());
            }
        }
        FieldControl::Url { .. } => {
            if !is_web_address(&value) {
                return Err("Enter a web address starting with http:// or https://.".to_owned());
            }
        }
        FieldControl::Tel { .. } => {
            let allowed = |c: char| c.is_ascii_digit() || " +()-.".contains(c);
            if !value.chars().all(allowed) || !value.chars().any(|c| c.is_ascii_digit()) {
                return Err(
                    "Enter a phone number: digits, spaces and the signs + ( ) - . only.".to_owned(),
                );
            }
        }
        FieldControl::Date { min, max } => {
            // ISO dates order as their text does.
            if !is_iso_date(&value) {
                return Err("Enter a date as YYYY-MM-DD.".to_owned());
            }
            if let Some(min) = min
                && value.as_str() < min.as_str()
            {
                return Err(format!("Choose a date from {min} on."));
            }
            if let Some(max) = max
                && value.as_str() > max.as_str()
            {
                return Err(format!("Choose a date up to {max}."));
            }
        }
        FieldControl::Number { min, max, step } => {
            return number(&value, *min, *max, *step).map(Some);
        }
        FieldControl::Choice { options, .. } => {
            if !options.iter().any(|o| o.value == value) {
                return Err("Choose one of the options.".to_owned());
            }
        }
        FieldControl::Checkbox {} | FieldControl::Hidden { .. } => {}
    }
    Ok(Some(Json::String(value)))
}

/// A multiple choice: each value one of `options`, kept once each, in the options' order.
/// `min_choices` holds once anything is chosen, or when the field is required.
fn several<'a, I: Iterator<Item = &'a str>>(
    required: bool,
    options: &[ChoiceOption],
    min: Option<u32>,
    max: Option<u32>,
    posted: impl Fn() -> I,
) -> Result<Option<Json>, String> {
    let given = || posted().filter(|v| !v.is_empty());
    if given().any(|v| !options.iter().any(|o| o.value == v)) {
        return Err("Choose only from the options.".to_owned());
    }
    let chosen: Vec<&str> = options
        .iter()
        .map(|o| o.value.as_str())
        .filter(|value| given().any(|v| v == *value))
        .collect();
    if chosen.is_empty() {
        return if required {
            Err("Choose at least one.".to_owned())
        } else {
            Ok(None)
        };
    }
    if let Some(min) = min
        && chosen.len() < min as usize
    {
        return Err(format!("Choose at least {min}."));
    }
    if let Some(max) = max
        && chosen.len() > max as usize
    {
        return Err(format!("Choose at most {max}."));
    }
    Ok(Some(Json::from(chosen)))
}

/// `raw` as it is checked and stored: control characters dropped, except newlines and tabs
/// when `multiline`, where a CRLF (what browsers post) or a lone CR is one newline; then
/// trimmed.
fn clean(raw: &str, multiline: bool) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\r' if multiline => {
                chars.next_if_eq(&'\n');
                out.push('\n');
            }
            '\n' | '\t' if multiline => out.push(c),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out.trim().to_owned()
}

/// Whether `value` is an `http` or `https` URL with a host and no whitespace.
fn is_web_address(value: &str) -> bool {
    let Some((scheme, rest)) = value.split_once("://") else {
        return false;
    };
    let host = rest.split(['/', '?', '#', '\\']).next().unwrap_or("");
    (scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https"))
        && !host.is_empty()
        && !value.chars().any(char::is_whitespace)
}

/// `value` as a JSON number within `min`..=`max`, a whole number of `step`s from `min` (or
/// from 0), as the browser's own check counts them.
fn number(
    value: &str,
    min: Option<f64>,
    max: Option<f64>,
    step: Option<f64>,
) -> Result<Json, String> {
    let not_a_number = || "Enter a number.".to_owned();
    // `f64`'s parser also takes `inf` and `nan`.
    let decimal = |c: char| c.is_ascii_digit() || matches!(c, '+' | '-' | '.' | 'e' | 'E');
    if !value.chars().all(decimal) {
        return Err(not_a_number());
    }
    let parsed: f64 = value.parse().map_err(|_| not_a_number())?;
    let whole = !value.contains(['.', 'e', 'E']);
    // A whole number is stored exactly or not at all: rounding a long one would store
    // digits nobody typed.
    let stored = if whole {
        value.parse::<i64>().ok().map(Number::from)
    } else {
        Number::from_f64(parsed)
    }
    .ok_or_else(|| "This number is too large.".to_owned())?;
    if let Some(min) = min
        && parsed < min
    {
        return Err(format!("Enter a number from {min} up."));
    }
    if let Some(max) = max
        && parsed > max
    {
        return Err(format!("Enter a number up to {max}."));
    }
    if let Some(step) = step.filter(|s| s.is_finite() && *s > 0.0) {
        let base = min.unwrap_or(0.0);
        let nearest = base + ((parsed - base) / step).round() * step;
        // Decimal steps aren't exact in binary (0.07 / 0.01): allow the rounding, no more.
        let slack = (step * 1e-6).max(parsed.abs() * 4.0 * f64::EPSILON);
        if (parsed - nearest).abs() > slack {
            return Err(match min {
                None if step == 1.0 => "Enter a whole number.".to_owned(),
                None => format!("Enter a multiple of {step}."),
                Some(min) => format!("Enter a number in steps of {step} from {min}."),
            });
        }
    }
    Ok(Json::Number(stored))
}

/// `n` characters, in words.
fn characters(n: u32) -> String {
    if n == 1 {
        "1 character".to_owned()
    } else {
        format!("{n} characters")
    }
}

#[cfg(test)]
#[path = "validate_tests.rs"]
mod tests;
