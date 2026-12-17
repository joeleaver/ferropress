//! A form's fields and submit button (`docs/design/forms.md`, 2.6), inside the form being
//! rendered ([`FormScope`]).
//!
//! ```html
//! <div class="fp-field fp-field--email" data-fp-field="email">
//!   <label class="fp-field__label" for="f-<key>-email">Your email<span class="fp-field__required" aria-hidden="true">*</span></label>
//!   <input class="fp-field__input" id="f-<key>-email" name="email" type="email" required
//!          maxlength="254" autocomplete="email" aria-describedby="f-<key>-email-help f-<key>-email-err">
//!   <p class="fp-field__help" id="f-<key>-email-help">We never share it.</p>
//!   <p class="fp-field__error" id="f-<key>-email-err" data-fp-field-error hidden></p>
//! </div>
//! ```
//!
//! A `checkbox` puts its input before its label. A `choice` shown as radios or checkboxes
//! is a `<fieldset class="fp-field …">` whose `<legend class="fp-field__label">` is the
//! label, holding a `div.fp-field__options` of `label.fp-field__option`s, each wrapping its
//! input. A `hidden` field renders nothing: the server stores its fixed value.
//!
//! Every attribute the browser checks with (`required`, `maxlength`, `min`, …) mirrors the
//! server's rule, so most mistakes are caught before posting; the server stays the
//! authority. An error shown again fills the error slot (no `hidden`) and marks the control
//! `aria-invalid="true"`.

use std::fmt::Write as _;

use ferropress_core::FieldControl;
use ferropress_core::block::{ChoiceDisplay, ChoiceOption};

use crate::form::{FormScope, attr, text};

/// A `form_field` block's parts.
pub(crate) struct Field<'a> {
    pub(crate) name: &'a str,
    pub(crate) label: &'a str,
    pub(crate) label_hidden: bool,
    pub(crate) help: &'a str,
    pub(crate) required: bool,
    pub(crate) control: &'a FieldControl,
}

/// The inline style that hides a label from sight but not from screen readers. Inline, so
/// an author's "hide the label" holds whatever the theme's CSS says.
const VISUALLY_HIDDEN: &str = " style=\"position:absolute;width:1px;height:1px;\
    overflow:hidden;clip:rect(0 0 0 0);clip-path:inset(50%);white-space:nowrap\"";

/// The submit button.
pub(crate) fn submit(scope: &FormScope<'_>, label: &str) -> String {
    let disabled = if scope.disabled { " disabled" } else { "" };
    format!(
        "<button class=\"fp-form__submit\" type=\"submit\"{disabled}>{}</button>",
        scope.authored(label)
    )
}

/// One field (module docs).
pub(crate) fn field(scope: &FormScope<'_>, field: &Field<'_>) -> String {
    let control = field.control;
    if matches!(control, FieldControl::Hidden { .. }) {
        return String::new();
    }
    let name = field.name;
    let kind = control.type_name();
    let error = scope.error(name);
    let help_id = scope.id(name, "-help");
    let err_id = scope.id(name, "-err");
    let described = if field.help.is_empty() {
        err_id.clone()
    } else {
        format!("{help_id} {err_id}")
    };
    let common = Common {
        field: name.to_owned(),
        id: scope.id(name, ""),
        name: attr(name),
        described,
        required: field.required,
        disabled: scope.disabled,
        invalid: error.is_some(),
    };
    let label = label_text(scope, field);
    let label_style = if field.label_hidden {
        VISUALLY_HIDDEN
    } else {
        ""
    };
    let mut out = String::new();
    let grouped = matches!(
        control,
        FieldControl::Choice { display, .. }
            if *display == ChoiceDisplay::Radios || *display == ChoiceDisplay::Checkboxes
    );
    if grouped {
        let _ = write!(
            out,
            "<fieldset class=\"fp-field fp-field--{kind}\" data-fp-field=\"{}\" \
             aria-describedby=\"{}\"><legend class=\"fp-field__label\"{label_style}>{label}</legend>",
            common.name, common.described
        );
    } else {
        let _ = write!(
            out,
            "<div class=\"fp-field fp-field--{kind}\" data-fp-field=\"{}\">",
            common.name
        );
    }
    let for_label = format!(
        "<label class=\"fp-field__label\" for=\"{}\"{label_style}>{label}</label>",
        common.id
    );
    match control {
        FieldControl::Checkbox {} => {
            let checked = if scope.values(name).iter().any(|v| v == "on") {
                " checked"
            } else {
                ""
            };
            let _ = write!(
                out,
                "<input class=\"fp-field__input\" type=\"checkbox\" value=\"on\"{}{checked}>",
                common.attrs()
            );
            out.push_str(&for_label);
        }
        FieldControl::Choice {
            options,
            display,
            multiple,
            ..
        } => {
            if grouped {
                out.push_str(&options_group(scope, &common, options, *display));
            } else {
                out.push_str(&for_label);
                out.push_str(&select(scope, &common, options, *multiple));
            }
        }
        FieldControl::Textarea {
            placeholder,
            rows,
            min_len,
            ..
        } => {
            out.push_str(&for_label);
            let mut attrs = common.attrs();
            if let Some(rows) = rows {
                let _ = write!(attrs, " rows=\"{rows}\"");
            }
            push_lengths(&mut attrs, *min_len, control.max_chars());
            push_placeholder(&mut attrs, placeholder);
            let value = scope.values(name).first().map_or("", String::as_str);
            let _ = write!(
                out,
                "<textarea class=\"fp-field__input\"{attrs}>{}{}</textarea>",
                // A parser drops a newline right after the tag, so one is given up for it.
                if value.starts_with(['\n', '\r']) {
                    "\n"
                } else {
                    ""
                },
                text(value)
            );
        }
        _ => {
            out.push_str(&for_label);
            out.push_str(&input(scope, &common, control));
        }
    }
    if !field.help.is_empty() {
        let _ = write!(
            out,
            "<p class=\"fp-field__help\" id=\"{help_id}\">{}</p>",
            scope.authored(field.help)
        );
    }
    match error {
        Some(message) => {
            let _ = write!(
                out,
                "<p class=\"fp-field__error\" id=\"{err_id}\" data-fp-field-error>{}</p>",
                text(message)
            );
        }
        None => {
            let _ = write!(
                out,
                "<p class=\"fp-field__error\" id=\"{err_id}\" data-fp-field-error hidden></p>"
            );
        }
    }
    out.push_str(if grouped { "</fieldset>" } else { "</div>" });
    out
}

/// The label's text, with the required marker (hidden from screen readers, which read the
/// control's `required`).
fn label_text(scope: &FormScope<'_>, field: &Field<'_>) -> String {
    let mut label = scope.authored(field.label);
    if field.required {
        label.push_str("<span class=\"fp-field__required\" aria-hidden=\"true\">*</span>");
    }
    label
}

/// The attributes every control of a field carries.
struct Common {
    /// The field's name as stored: what posted values are looked up by.
    field: String,
    id: String,
    /// The field name, attribute-escaped.
    name: String,
    /// The ids of the help and error slots.
    described: String,
    required: bool,
    disabled: bool,
    invalid: bool,
}

impl Common {
    /// ` id="…" name="…" required disabled aria-invalid="true" aria-describedby="…"`, each
    /// part only when it applies.
    fn attrs(&self) -> String {
        let mut out = format!(" id=\"{}\" name=\"{}\"", self.id, self.name);
        out.push_str(&self.states(self.required));
        let _ = write!(out, " aria-describedby=\"{}\"", self.described);
        out
    }

    /// ` required disabled aria-invalid="true"`, as they apply (`required` only when
    /// `required` says so: a group of checkboxes never carries it).
    fn states(&self, required: bool) -> String {
        let mut out = String::new();
        if required {
            out.push_str(" required");
        }
        if self.disabled {
            out.push_str(" disabled");
        }
        if self.invalid {
            out.push_str(" aria-invalid=\"true\"");
        }
        out
    }
}

/// ` minlength="…" maxlength="…"`, as set.
fn push_lengths(attrs: &mut String, min: Option<u32>, max: Option<u32>) {
    if let Some(min) = min.filter(|m| *m > 0) {
        let _ = write!(attrs, " minlength=\"{min}\"");
    }
    if let Some(max) = max {
        let _ = write!(attrs, " maxlength=\"{max}\"");
    }
}

/// ` placeholder="…"`, when set.
fn push_placeholder(attrs: &mut String, placeholder: &str) {
    if !placeholder.is_empty() {
        let _ = write!(attrs, " placeholder=\"{}\"", attr(placeholder));
    }
}

/// An `<input>` for the typed controls (`text`, `email`, `number`, `url`, `tel`, `date`).
fn input(scope: &FormScope<'_>, common: &Common, control: &FieldControl) -> String {
    let mut attrs = common.attrs();
    let input_type = match control {
        FieldControl::Text {
            placeholder,
            min_len,
            autocomplete,
            ..
        } => {
            push_lengths(&mut attrs, *min_len, control.max_chars());
            push_placeholder(&mut attrs, placeholder);
            // Only a token from the closed list (checked on save) is written.
            if let Some(token) = autocomplete.as_deref().and_then(|a| {
                ferropress_core::block::TEXT_AUTOCOMPLETE
                    .iter()
                    .find(|t| **t == a)
            }) {
                let _ = write!(attrs, " autocomplete=\"{token}\"");
            }
            "text"
        }
        FieldControl::Email { placeholder } => {
            push_lengths(&mut attrs, None, control.max_chars());
            push_placeholder(&mut attrs, placeholder);
            attrs.push_str(" autocomplete=\"email\"");
            "email"
        }
        FieldControl::Url { placeholder } => {
            push_lengths(&mut attrs, None, control.max_chars());
            push_placeholder(&mut attrs, placeholder);
            attrs.push_str(" autocomplete=\"url\"");
            "url"
        }
        FieldControl::Tel { placeholder } => {
            push_lengths(&mut attrs, None, control.max_chars());
            push_placeholder(&mut attrs, placeholder);
            attrs.push_str(" autocomplete=\"tel\"");
            "tel"
        }
        FieldControl::Number { min, max, step } => {
            for (key, value) in [("min", min), ("max", max)] {
                if let Some(v) = value.filter(|v| v.is_finite()) {
                    let _ = write!(attrs, " {key}=\"{v}\"");
                }
            }
            // Without a step the browser would allow only whole numbers; the server takes
            // any decimal then.
            match step.filter(|s| s.is_finite() && *s > 0.0) {
                Some(step) => {
                    let _ = write!(attrs, " step=\"{step}\"");
                }
                None => attrs.push_str(" step=\"any\""),
            }
            "number"
        }
        FieldControl::Date { min, max } => {
            for (key, value) in [("min", min), ("max", max)] {
                if let Some(date) = value
                    .as_deref()
                    .filter(|d| ferropress_core::block::is_iso_date(d))
                {
                    let _ = write!(attrs, " {key}=\"{date}\"");
                }
            }
            "date"
        }
        // The other controls are rendered by `field`.
        FieldControl::Textarea { .. }
        | FieldControl::Checkbox {}
        | FieldControl::Choice { .. }
        | FieldControl::Hidden { .. } => return String::new(),
    };
    let value = match scope.values(&common.field).first() {
        Some(v) => format!(" value=\"{}\"", attr(v)),
        None => String::new(),
    };
    format!("<input class=\"fp-field__input\" type=\"{input_type}\"{attrs}{value}>")
}

/// A `choice` shown as a `<select>` (one choice, or several with `multiple`). A single
/// select opens on an empty "Choose…" option, so `required` makes the visitor pick one.
fn select(
    scope: &FormScope<'_>,
    common: &Common,
    options: &[ChoiceOption],
    multiple: bool,
) -> String {
    let chosen = scope.values(&common.field);
    let mut out = format!("<select class=\"fp-field__input\"{}", common.attrs());
    if multiple {
        out.push_str(" multiple");
    }
    out.push('>');
    if !multiple {
        out.push_str("<option value=\"\">Choose…</option>");
    }
    for option in options {
        let selected = if chosen.contains(&option.value) {
            " selected"
        } else {
            ""
        };
        let _ = write!(
            out,
            "<option value=\"{}\"{selected}>{}</option>",
            attr(&option.value),
            scope.authored(&option.label)
        );
    }
    out.push_str("</select>");
    out
}

/// A `choice` shown as radio buttons or checkboxes, each wrapped in its label. A radio
/// group carries `required` on every radio (the browser then wants one of them); a group
/// of checkboxes carries none (on each box it would require every box), so its count
/// rules are the server's.
fn options_group(
    scope: &FormScope<'_>,
    common: &Common,
    options: &[ChoiceOption],
    display: ChoiceDisplay,
) -> String {
    let (input_type, required) = match display {
        ChoiceDisplay::Radios => ("radio", common.required),
        _ => ("checkbox", false),
    };
    let chosen = scope.values(&common.field);
    let states = common.states(required);
    let mut out = String::from("<div class=\"fp-field__options\">");
    for (i, option) in options.iter().enumerate() {
        let checked = if chosen.contains(&option.value) {
            " checked"
        } else {
            ""
        };
        let _ = write!(
            out,
            "<label class=\"fp-field__option\"><input class=\"fp-field__input\" \
             type=\"{input_type}\" id=\"{}-{}\" name=\"{}\" value=\"{}\"{states}{checked}> {}</label>",
            common.id,
            i + 1,
            common.name,
            attr(&option.value),
            scope.authored(&option.label)
        );
    }
    out.push_str("</div>");
    out
}
