//! A field's edits ([`FieldEdit`], [`edit_field`]): each change a field card makes,
//! checked against the body rules before it is kept.

use ferropress_core::block::{
    Block, BlockKind, CHOICE_OPTIONS_MAX, ChoiceOption, FIELD_HELP_MAX, FIELD_LABEL_MAX,
    FIELD_NAME_MAX, FIELD_PLACEHOLDER_MAX, FieldControl, HIDDEN_VALUE_MAX, RESERVED_FIELD_PREFIX,
    TEXT_MAX_LEN_CAP, TEXTAREA_MAX_LEN_CAP, TEXTAREA_ROWS_RANGE, is_choice_value, is_field_name,
    is_iso_date,
};

use super::{ChoiceShape, FieldType, option, propose_name};

/// One change to a field, as the author typed or chose it.
#[derive(Clone, Debug, PartialEq)]
pub enum FieldEdit {
    /// A new label; `follow` moves the name along with it ([`name_follows_label`](super::name_follows_label)
    /// and the field is new to the form: the card decides).
    Label {
        label: String,
        follow: bool,
    },
    Name(String),
    Help(String),
    Required(bool),
    LabelHidden(bool),
    Type(FieldType),
    Placeholder(String),
    MaxLen(String),
    Rows(String),
    /// A number's or a date's lowest value.
    Min(String),
    /// A number's or a date's highest value.
    Max(String),
    Step(String),
    Shape(ChoiceShape),
    OptionLabel(usize, String),
    OptionValue(usize, String),
    AddOption,
    RemoveOption(usize),
    HiddenValue(String),
}

pub(super) fn at_most(what: &str, text: &str, max: usize) -> Result<(), String> {
    let n = text.chars().count();
    if n > max {
        return Err(format!("The {what} is {n} characters; the most is {max}."));
    }
    Ok(())
}

/// A whole number typed for `what`, within `range`; `None` when the input is empty.
fn whole(
    what: &str,
    text: &str,
    range: std::ops::RangeInclusive<u32>,
) -> Result<Option<u32>, String> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    match text.parse::<u32>() {
        Ok(n) if range.contains(&n) => Ok(Some(n)),
        _ => Err(format!(
            "The {what} is a whole number from {} to {}.",
            range.start(),
            range.end()
        )),
    }
}

/// A number typed for `what`; `None` when the input is empty.
fn decimal(what: &str, text: &str) -> Result<Option<f64>, String> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    match text.parse::<f64>() {
        Ok(n) if n.is_finite() => Ok(Some(n)),
        _ => Err(format!("The {what} is a number, like 10 or 2.5.")),
    }
}

/// A date typed for `what`; `None` when the input is empty.
fn date(what: &str, text: &str) -> Result<Option<String>, String> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    if is_iso_date(text) {
        Ok(Some(text.to_owned()))
    } else {
        Err(format!("The {what} is a date written 2026-12-31."))
    }
}

/// The control's placeholder, for the kinds that have one.
fn placeholder_of(control: &FieldControl) -> String {
    match control {
        FieldControl::Text { placeholder, .. }
        | FieldControl::Textarea { placeholder, .. }
        | FieldControl::Email { placeholder }
        | FieldControl::Url { placeholder }
        | FieldControl::Tel { placeholder } => placeholder.clone(),
        _ => String::new(),
    }
}

/// Apply `edit` to the field `block`; `Err` says why the input can't be kept.
pub fn edit_field(block: &Block, edit: FieldEdit) -> Result<Block, String> {
    let mut out = block.clone();
    let BlockKind::FormField {
        name,
        label,
        label_hidden,
        help,
        required,
        control,
    } = &mut out.kind
    else {
        return Err("This block isn\u{2019}t a form field.".to_owned());
    };
    match edit {
        FieldEdit::Label { label: new, follow } => {
            if new.trim().is_empty() {
                return Err("A field needs a label (screen readers read it).".to_owned());
            }
            at_most("label", &new, FIELD_LABEL_MAX)?;
            if follow {
                *name = propose_name(&new, &[]);
            }
            *label = new;
        }
        FieldEdit::Name(new) => {
            let new = new.trim().to_owned();
            if !is_field_name(&new) {
                return Err(format!(
                    "A name is a lowercase letter, then up to {} lowercase letters, digits or \
                     underscores, and doesn\u{2019}t start with \u{201c}{RESERVED_FIELD_PREFIX}\u{201d}.",
                    FIELD_NAME_MAX - 1
                ));
            }
            *name = new;
        }
        FieldEdit::Help(new) => {
            at_most("help text", &new, FIELD_HELP_MAX)?;
            *help = new;
        }
        FieldEdit::Required(on) => {
            if on && matches!(control, FieldControl::Hidden { .. }) {
                return Err(
                    "A hidden field can\u{2019}t be required: its value is fixed.".to_owned(),
                );
            }
            *required = on;
        }
        FieldEdit::LabelHidden(on) => *label_hidden = on,
        FieldEdit::Type(ty) => {
            if FieldType::of(control) != ty {
                *control = ty.control(placeholder_of(control));
                if ty == FieldType::Hidden {
                    *required = false;
                }
            }
        }
        FieldEdit::Placeholder(new) => {
            at_most("placeholder", &new, FIELD_PLACEHOLDER_MAX)?;
            match control {
                FieldControl::Text { placeholder, .. }
                | FieldControl::Textarea { placeholder, .. }
                | FieldControl::Email { placeholder }
                | FieldControl::Url { placeholder }
                | FieldControl::Tel { placeholder } => *placeholder = new,
                _ => return Err("This kind of field has no placeholder.".to_owned()),
            }
        }
        FieldEdit::MaxLen(text) => match control {
            FieldControl::Text {
                max_len, min_len, ..
            } => {
                let n = whole("longest answer", &text, 1..=TEXT_MAX_LEN_CAP)?;
                check_min_len(*min_len, n)?;
                *max_len = n;
            }
            FieldControl::Textarea {
                max_len, min_len, ..
            } => {
                let n = whole("longest answer", &text, 1..=TEXTAREA_MAX_LEN_CAP)?;
                check_min_len(*min_len, n)?;
                *max_len = n;
            }
            _ => return Err("This kind of field has a fixed length.".to_owned()),
        },
        FieldEdit::Rows(text) => {
            let FieldControl::Textarea { rows, .. } = control else {
                return Err("Only a message field has rows.".to_owned());
            };
            let range =
                u32::from(*TEXTAREA_ROWS_RANGE.start())..=u32::from(*TEXTAREA_ROWS_RANGE.end());
            *rows = whole("number of rows", &text, range)?.map(|n| n as u8);
        }
        FieldEdit::Min(text) => match control {
            FieldControl::Number { min, max, .. } => {
                let n = decimal("lowest value", &text)?;
                ordered_numbers(n, *max)?;
                *min = n;
            }
            FieldControl::Date { min, max } => {
                let d = date("earliest date", &text)?;
                ordered_dates(d.as_deref(), max.as_deref())?;
                *min = d;
            }
            _ => return Err("This kind of field has no lowest value.".to_owned()),
        },
        FieldEdit::Max(text) => match control {
            FieldControl::Number { min, max, .. } => {
                let n = decimal("highest value", &text)?;
                ordered_numbers(*min, n)?;
                *max = n;
            }
            FieldControl::Date { min, max } => {
                let d = date("latest date", &text)?;
                ordered_dates(min.as_deref(), d.as_deref())?;
                *max = d;
            }
            _ => return Err("This kind of field has no highest value.".to_owned()),
        },
        FieldEdit::Step(text) => {
            let FieldControl::Number { step, .. } = control else {
                return Err("Only a number field has a step.".to_owned());
            };
            let n = decimal("step", &text)?;
            if n.is_some_and(|s| s <= 0.0) {
                return Err("The step is more than 0 (1 for whole numbers).".to_owned());
            }
            *step = n;
        }
        FieldEdit::Shape(shape) => {
            let FieldControl::Choice {
                display,
                multiple,
                min_choices,
                max_choices,
                ..
            } = control
            else {
                return Err("Only a choice field has a shape.".to_owned());
            };
            (*display, *multiple) = shape.parts();
            if !*multiple {
                (*min_choices, *max_choices) = (None, None);
            }
        }
        FieldEdit::OptionLabel(i, text) => {
            let opt = option_mut(control, i)?;
            if text.trim().is_empty() {
                return Err("An option needs a label.".to_owned());
            }
            at_most("option\u{2019}s label", &text, FIELD_HELP_MAX)?;
            opt.label = text;
        }
        FieldEdit::OptionValue(i, text) => {
            let text = text.trim().to_owned();
            if !is_choice_value(&text) {
                return Err(
                    "An option\u{2019}s stored value is 1 to 64 letters, digits, - or _."
                        .to_owned(),
                );
            }
            let FieldControl::Choice { options, .. } = control else {
                return Err("Only a choice field has options.".to_owned());
            };
            if options
                .iter()
                .enumerate()
                .any(|(j, o)| j != i && o.value == text)
            {
                return Err(format!(
                    "Another option is stored as \u{201c}{text}\u{201d}."
                ));
            }
            option_mut(control, i)?.value = text;
        }
        FieldEdit::AddOption => {
            let FieldControl::Choice { options, .. } = control else {
                return Err("Only a choice field has options.".to_owned());
            };
            if options.len() >= CHOICE_OPTIONS_MAX {
                return Err(format!(
                    "A choice has at most {CHOICE_OPTIONS_MAX} options."
                ));
            }
            let next = (options.len() + 1..)
                .map(option)
                .find(|o| options.iter().all(|e| e.value != o.value))
                .unwrap_or_else(|| option(options.len() + 1));
            options.push(next);
        }
        FieldEdit::RemoveOption(i) => {
            let FieldControl::Choice { options, .. } = control else {
                return Err("Only a choice field has options.".to_owned());
            };
            if options.len() <= 1 {
                return Err("A choice keeps at least one option.".to_owned());
            }
            if i >= options.len() {
                return Err("That option is gone.".to_owned());
            }
            options.remove(i);
        }
        FieldEdit::HiddenValue(text) => {
            let FieldControl::Hidden { value } = control else {
                return Err("Only a hidden field has a fixed value.".to_owned());
            };
            at_most("value", &text, HIDDEN_VALUE_MAX)?;
            *value = text;
        }
    }
    Ok(out)
}

fn option_mut(control: &mut FieldControl, i: usize) -> Result<&mut ChoiceOption, String> {
    match control {
        FieldControl::Choice { options, .. } => options
            .get_mut(i)
            .ok_or_else(|| "That option is gone.".to_owned()),
        _ => Err("Only a choice field has options.".to_owned()),
    }
}

fn check_min_len(min_len: Option<u32>, max_len: Option<u32>) -> Result<(), String> {
    match (min_len, max_len) {
        (Some(min), Some(max)) if min > max => Err(format!(
            "The longest answer can\u{2019}t be under the shortest ({min})."
        )),
        _ => Ok(()),
    }
}

fn ordered_numbers(min: Option<f64>, max: Option<f64>) -> Result<(), String> {
    match (min, max) {
        (Some(lo), Some(hi)) if lo > hi => {
            Err("The lowest value can\u{2019}t be over the highest.".to_owned())
        }
        _ => Ok(()),
    }
}

fn ordered_dates(min: Option<&str>, max: Option<&str>) -> Result<(), String> {
    match (min, max) {
        // ISO dates compare as text.
        (Some(lo), Some(hi)) if lo > hi => {
            Err("The earliest date can\u{2019}t be after the latest.".to_owned())
        }
        _ => Ok(()),
    }
}
