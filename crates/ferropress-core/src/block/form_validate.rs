//! The save rules of form blocks (`docs/design/forms.md`, 1.4).
//!
//! The per-block rules run in the ordinary walk ([`BlockTree::validate`]'s), with
//! `Within::in_form` saying whether the walk is in a form's body: a `form_field` or
//! `form_submit` is refused outside one (a post body can never hold a field that posts
//! nowhere) and a `form_embed` inside one (no nested forms). Each field's attributes are
//! checked there too. The rules about a form as a whole (one submit button, unique names,
//! the field and option counts, the size budget) need the whole tree, so
//! [`BlockTree::validate_form_body`] checks them in one pass after the walk.

use std::collections::HashMap;

use super::form_budget::{
    FORM_CHOICE_OPTIONS_MAX, FORM_FIELDS_MAX, FormBodyBudget, form_body_worst_case,
};
use super::validate::{Within, invalid, one_of};
use super::{
    Block, BlockKind, BlockTree, CHOICE_OPTIONS_MAX, ChoiceDisplay, FIELD_HELP_MAX,
    FIELD_LABEL_MAX, FIELD_PLACEHOLDER_MAX, FieldControl, HIDDEN_VALUE_MAX, TEXT_AUTOCOMPLETE,
    TEXT_MAX_LEN_CAP, TEXTAREA_MAX_LEN_CAP, TEXTAREA_ROWS_RANGE, is_choice_value, is_field_name,
    is_iso_date,
};
use crate::error::{CoreError, Result};

impl BlockTree {
    /// Check a form's body: every rule of [`Self::validate`], with form blocks allowed,
    /// then the rules of a form as a whole:
    ///
    /// - exactly one `form_submit`;
    /// - at least one field that is not `hidden`, and at most [`FORM_FIELDS_MAX`] fields;
    /// - at most [`FORM_CHOICE_OPTIONS_MAX`] `choice` options in all;
    /// - field `name`s unique;
    /// - filled to every field's limit, the body fits [`super::FORM_BODY_MAX`]
    ///   ([`form_body_worst_case`]).
    ///
    /// Answers the budget it checked. Every write of a form body goes through this (the
    /// form service), so no path skips it.
    pub fn validate_form_body(&self) -> Result<FormBodyBudget> {
        self.validate_within(Within {
            in_form: true,
            ..Within::default()
        })?;

        let mut fields: Vec<(&str, &Block, String)> = Vec::new();
        let mut submits = Vec::new();
        for (i, block) in self.blocks.iter().enumerate() {
            gather(block, &format!("blocks[{i}]"), &mut fields, &mut submits);
        }
        match submits.len() {
            1 => {}
            0 => return Err(form_error("a form needs a submit button".to_owned())),
            n => {
                return Err(form_error(format!(
                    "a form has one submit button, not {n} (at {})",
                    submits.join(", ")
                )));
            }
        }
        if fields.len() > FORM_FIELDS_MAX {
            return Err(form_error(format!(
                "a form has at most {FORM_FIELDS_MAX} fields, not {}",
                fields.len()
            )));
        }
        let visible = fields.iter().any(|(_, block, _)| {
            !matches!(
                block.kind,
                BlockKind::FormField {
                    control: FieldControl::Hidden { .. },
                    ..
                }
            )
        });
        if !visible {
            return Err(form_error(
                "a form needs at least one field a visitor fills in (not hidden)".to_owned(),
            ));
        }
        let options: usize = fields
            .iter()
            .map(|(_, block, _)| match &block.kind {
                BlockKind::FormField {
                    control: FieldControl::Choice { options, .. },
                    ..
                } => options.len(),
                _ => 0,
            })
            .sum();
        if options > FORM_CHOICE_OPTIONS_MAX {
            return Err(form_error(format!(
                "a form's choice fields offer at most {FORM_CHOICE_OPTIONS_MAX} options in all, \
                 not {options}"
            )));
        }
        let mut names: HashMap<&str, &str> = HashMap::new();
        for (name, _, path) in &fields {
            if let Some(first) = names.insert(name, path) {
                return Err(invalid(
                    path,
                    "form_field",
                    format!("name {name:?} is already {first}'s; each field needs its own"),
                ));
            }
        }
        let budget = form_body_worst_case(self);
        if !budget.fits() {
            return Err(form_error(budget.overflow_message()));
        }
        Ok(budget)
    }
}

fn form_error(detail: String) -> CoreError {
    CoreError::Validation(format!("form: {detail}"))
}

/// Every field (its name, block and path) and every submit button's path, in document
/// order.
fn gather<'a>(
    block: &'a Block,
    path: &str,
    fields: &mut Vec<(&'a str, &'a Block, String)>,
    submits: &mut Vec<String>,
) {
    match &block.kind {
        BlockKind::FormField { name, .. } => fields.push((name, block, path.to_owned())),
        BlockKind::FormSubmit { .. } => submits.push(path.to_owned()),
        _ => {}
    }
    for (i, child) in block.children.iter().enumerate() {
        gather(child, &format!("{path}.children[{i}]"), fields, submits);
    }
}

/// Refuse `value` if it is longer than `max` characters.
fn at_most(path: &str, what: &str, field: &str, value: &str, max: usize) -> Result<()> {
    let n = value.chars().count();
    if n > max {
        return Err(invalid(
            path,
            what,
            format!("{field} is {n} characters; the most is {max}"),
        ));
    }
    Ok(())
}

impl Block {
    /// The rules of a form block where it sits (module docs), and that it holds no
    /// children. `Ok` for any other kind.
    pub(super) fn validate_form_block(&self, path: &str, within: Within) -> Result<()> {
        let what = self.kind.type_name();
        let is_form_input = matches!(
            self.kind,
            BlockKind::FormField { .. } | BlockKind::FormSubmit { .. }
        );
        if is_form_input && !within.in_form {
            return Err(invalid(
                path,
                what,
                "a form's fields and submit button belong only in a form".to_owned(),
            ));
        }
        match &self.kind {
            BlockKind::FormField {
                name,
                label,
                label_hidden: _,
                help,
                required,
                control,
            } => {
                if !is_field_name(name) {
                    return Err(invalid(
                        path,
                        what,
                        format!(
                            "name {name:?} must be a lowercase letter then up to 62 lowercase \
                             letters, digits or underscores, not starting with \"fp_\""
                        ),
                    ));
                }
                if label.trim().is_empty() {
                    return Err(invalid(path, what, "a field needs a label".to_owned()));
                }
                at_most(path, what, "label", label, FIELD_LABEL_MAX)?;
                at_most(path, what, "help", help, FIELD_HELP_MAX)?;
                if *required && matches!(control, FieldControl::Hidden { .. }) {
                    return Err(invalid(
                        path,
                        what,
                        "a hidden field can't be required (its value is fixed)".to_owned(),
                    ));
                }
                validate_control(path, control)?;
            }
            BlockKind::FormSubmit { label } => {
                if label.trim().is_empty() {
                    return Err(invalid(
                        path,
                        what,
                        "a submit button needs a label".to_owned(),
                    ));
                }
                at_most(path, what, "label", label, FIELD_LABEL_MAX)?;
            }
            BlockKind::FormEmbed { form } => {
                if within.in_form {
                    return Err(invalid(
                        path,
                        what,
                        "a form can't hold another form".to_owned(),
                    ));
                }
                if !crate::is_media_token(form) {
                    return Err(invalid(
                        path,
                        what,
                        format!("form {form:?} is not a form's uuid"),
                    ));
                }
            }
            _ => return Ok(()),
        }
        if !self.children.is_empty() {
            return Err(invalid(
                path,
                what,
                format!("a {what} block holds no children"),
            ));
        }
        Ok(())
    }
}

/// The attributes of one field's control, within their caps.
fn validate_control(path: &str, control: &FieldControl) -> Result<()> {
    let what = "form_field";
    let lengths = |min: &Option<u32>, max: &Option<u32>, cap: u32| -> Result<()> {
        if let Some(max) = max
            && !(1..=cap).contains(max)
        {
            return Err(invalid(
                path,
                what,
                format!("max_len {max} is outside 1..={cap}"),
            ));
        }
        let effective_max = control.max_chars().unwrap_or(cap);
        if let Some(min) = min
            && *min > effective_max
        {
            return Err(invalid(
                path,
                what,
                format!("min_len {min} is more than the maximum length {effective_max}"),
            ));
        }
        Ok(())
    };
    match control {
        FieldControl::Text {
            placeholder,
            min_len,
            max_len,
            autocomplete,
        } => {
            at_most(
                path,
                what,
                "placeholder",
                placeholder,
                FIELD_PLACEHOLDER_MAX,
            )?;
            lengths(min_len, max_len, TEXT_MAX_LEN_CAP)?;
            if let Some(token) = autocomplete {
                one_of(path, what, "autocomplete", token, &TEXT_AUTOCOMPLETE)?;
            }
        }
        FieldControl::Textarea {
            placeholder,
            rows,
            min_len,
            max_len,
        } => {
            at_most(
                path,
                what,
                "placeholder",
                placeholder,
                FIELD_PLACEHOLDER_MAX,
            )?;
            lengths(min_len, max_len, TEXTAREA_MAX_LEN_CAP)?;
            if let Some(rows) = rows
                && !TEXTAREA_ROWS_RANGE.contains(rows)
            {
                return Err(invalid(
                    path,
                    what,
                    format!(
                        "rows {rows} is outside {}..={}",
                        TEXTAREA_ROWS_RANGE.start(),
                        TEXTAREA_ROWS_RANGE.end()
                    ),
                ));
            }
        }
        FieldControl::Email { placeholder }
        | FieldControl::Url { placeholder }
        | FieldControl::Tel { placeholder } => {
            at_most(
                path,
                what,
                "placeholder",
                placeholder,
                FIELD_PLACEHOLDER_MAX,
            )?;
        }
        FieldControl::Number { min, max, step } => {
            for (field, value) in [("min", min), ("max", max), ("step", step)] {
                if let Some(v) = value
                    && !v.is_finite()
                {
                    return Err(invalid(path, what, format!("{field} must be a number")));
                }
            }
            if let (Some(min), Some(max)) = (min, max)
                && min > max
            {
                return Err(invalid(
                    path,
                    what,
                    format!("min {min} is more than max {max}"),
                ));
            }
            if let Some(step) = step
                && *step <= 0.0
            {
                return Err(invalid(path, what, format!("step {step} must be positive")));
            }
        }
        FieldControl::Date { min, max } => {
            for (field, value) in [("min", min), ("max", max)] {
                if let Some(v) = value
                    && !is_iso_date(v)
                {
                    return Err(invalid(
                        path,
                        what,
                        format!("{field} {v:?} is not a date (YYYY-MM-DD)"),
                    ));
                }
            }
            // ISO dates order as strings.
            if let (Some(min), Some(max)) = (min, max)
                && min > max
            {
                return Err(invalid(path, what, format!("min {min} is after max {max}")));
            }
        }
        FieldControl::Checkbox {} => {}
        FieldControl::Choice {
            options,
            display,
            multiple,
            min_choices,
            max_choices,
        } => validate_choice(
            path,
            options,
            *display,
            *multiple,
            *min_choices,
            *max_choices,
        )?,
        FieldControl::Hidden { value } => {
            at_most(path, what, "value", value, HIDDEN_VALUE_MAX)?;
        }
    }
    Ok(())
}

fn validate_choice(
    path: &str,
    options: &[super::ChoiceOption],
    display: ChoiceDisplay,
    multiple: bool,
    min_choices: Option<u32>,
    max_choices: Option<u32>,
) -> Result<()> {
    let what = "form_field";
    if !(1..=CHOICE_OPTIONS_MAX).contains(&options.len()) {
        return Err(invalid(
            path,
            what,
            format!(
                "a choice offers 1 to {CHOICE_OPTIONS_MAX} options, not {}",
                options.len()
            ),
        ));
    }
    let mut seen = std::collections::HashSet::new();
    for (i, option) in options.iter().enumerate() {
        if !is_choice_value(&option.value) {
            return Err(invalid(
                path,
                what,
                format!(
                    "options[{i}].value {:?} must be 1 to 64 letters, digits, - or _",
                    option.value
                ),
            ));
        }
        if !seen.insert(option.value.as_str()) {
            return Err(invalid(
                path,
                what,
                format!("options[{i}].value {:?} is used twice", option.value),
            ));
        }
        if option.label.trim().is_empty() {
            return Err(invalid(path, what, format!("options[{i}] needs a label")));
        }
        at_most(
            path,
            what,
            &format!("options[{i}].label"),
            &option.label,
            FIELD_HELP_MAX,
        )?;
    }
    match (display, multiple) {
        (ChoiceDisplay::Radios, true) => {
            return Err(invalid(
                path,
                what,
                "radios choose one; use checkboxes or a select for several".to_owned(),
            ));
        }
        (ChoiceDisplay::Checkboxes, false) => {
            return Err(invalid(
                path,
                what,
                "checkboxes choose several (multiple); use radios or a select for one".to_owned(),
            ));
        }
        _ => {}
    }
    if !multiple && (min_choices.is_some() || max_choices.is_some()) {
        return Err(invalid(
            path,
            what,
            "min_choices and max_choices are for a multiple choice".to_owned(),
        ));
    }
    let count = options.len() as u32;
    if let Some(max) = max_choices
        && !(1..=count).contains(&max)
    {
        return Err(invalid(
            path,
            what,
            format!("max_choices {max} is outside 1..={count}"),
        ));
    }
    if let Some(min) = min_choices
        && min > max_choices.unwrap_or(count)
    {
        return Err(invalid(
            path,
            what,
            format!("min_choices {min} is more than can be chosen"),
        ));
    }
    Ok(())
}
