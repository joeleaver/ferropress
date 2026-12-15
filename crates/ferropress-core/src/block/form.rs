//! The inputs of a form: what a [`FormField`](super::BlockKind::FormField) block holds
//! (`docs/design/forms.md`, 1.2).
//!
//! One `form_field` block kind carries a typed [`FieldControl`], rather than a kind per
//! input type, because the label, help text, `required` flag and machine `name` are common
//! to every input. Each control has its own attributes and server rules; the limits they
//! may take are the constants below, checked on save ([`super::BlockTree::validate_form_body`]).

use std::ops::RangeInclusive;

/// The longest a field's machine `name` may be, in bytes (`[a-z][a-z0-9_]{0,62}`).
pub const FIELD_NAME_MAX: usize = 63;

/// The prefix no field `name` may start with: the reserved keys a rendered form posts
/// besides its fields (`fp_from`, `fp_v`, the honeypot, the ticket, a challenge).
pub const RESERVED_FIELD_PREFIX: &str = "fp_";

/// The longest a field's label may be, in characters.
pub const FIELD_LABEL_MAX: usize = 500;

/// The longest a field's help text or a choice option's label may be, in characters.
pub const FIELD_HELP_MAX: usize = 1_000;

/// The longest a placeholder may be, in characters.
pub const FIELD_PLACEHOLDER_MAX: usize = 200;

/// The longest a `hidden` field's fixed value may be, in characters.
pub const HIDDEN_VALUE_MAX: usize = 1_000;

/// A `text` field's maximum length when it sets none, and the most it may set.
pub const TEXT_MAX_LEN_DEFAULT: u32 = 200;
/// The most a `text` field's `max_len` may be.
pub const TEXT_MAX_LEN_CAP: u32 = 1_000;
/// A `textarea`'s maximum length when it sets none.
pub const TEXTAREA_MAX_LEN_DEFAULT: u32 = 5_000;
/// The most a `textarea`'s `max_len` may be.
pub const TEXTAREA_MAX_LEN_CAP: u32 = 20_000;
/// The rows a `textarea` may ask for.
pub const TEXTAREA_ROWS_RANGE: RangeInclusive<u8> = 1..=50;

/// The fixed maximum lengths, in characters, of the controls whose length isn't set by
/// the author.
pub const EMAIL_MAX_LEN: u32 = 254;
/// See [`EMAIL_MAX_LEN`].
pub const URL_MAX_LEN: u32 = 2_000;
/// See [`EMAIL_MAX_LEN`].
pub const TEL_MAX_LEN: u32 = 40;
/// See [`EMAIL_MAX_LEN`].
pub const NUMBER_MAX_LEN: u32 = 40;
/// See [`EMAIL_MAX_LEN`] (`YYYY-MM-DD`).
pub const DATE_MAX_LEN: u32 = 10;

/// The most options one `choice` field may offer.
pub const CHOICE_OPTIONS_MAX: usize = 100;
/// The longest a choice option's `value` may be (`[A-Za-z0-9_-]{1,64}`).
pub const CHOICE_VALUE_MAX: usize = 64;

/// The `autocomplete` tokens a `text` field may name: the personal and address tokens of
/// the HTML autofill list that a plain text input carries. (`email`, `tel` and `url`
/// fields get theirs from their control.)
pub const TEXT_AUTOCOMPLETE: [&str; 19] = [
    "off",
    "name",
    "honorific-prefix",
    "given-name",
    "additional-name",
    "family-name",
    "honorific-suffix",
    "nickname",
    "organization",
    "organization-title",
    "street-address",
    "address-line1",
    "address-line2",
    "address-line3",
    "address-level1",
    "address-level2",
    "postal-code",
    "country",
    "country-name",
];

/// The kind of input a form field is, with its own attributes and rules. Tagged by
/// `type` on the wire. Every attribute past the required ones is optional and
/// serde-defaulted.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum FieldControl {
    /// `<input type="text">`.
    Text {
        #[serde(default, skip_serializing_if = "String::is_empty")]
        placeholder: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        min_len: Option<u32>,
        /// `None`: [`TEXT_MAX_LEN_DEFAULT`]. At most [`TEXT_MAX_LEN_CAP`].
        #[serde(default, skip_serializing_if = "Option::is_none")]
        max_len: Option<u32>,
        /// One of [`TEXT_AUTOCOMPLETE`].
        #[serde(default, skip_serializing_if = "Option::is_none")]
        autocomplete: Option<String>,
    },
    /// `<input type="email">`, at most [`EMAIL_MAX_LEN`] characters.
    Email {
        #[serde(default, skip_serializing_if = "String::is_empty")]
        placeholder: String,
    },
    /// `<textarea>`. Keeps newlines.
    Textarea {
        #[serde(default, skip_serializing_if = "String::is_empty")]
        placeholder: String,
        /// Within [`TEXTAREA_ROWS_RANGE`]; `None`: the theme's.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rows: Option<u8>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        min_len: Option<u32>,
        /// `None`: [`TEXTAREA_MAX_LEN_DEFAULT`]. At most [`TEXTAREA_MAX_LEN_CAP`].
        #[serde(default, skip_serializing_if = "Option::is_none")]
        max_len: Option<u32>,
    },
    /// `<input type="number">`: a decimal, stored as a JSON number.
    Number {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        min: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        max: Option<f64>,
        /// The granularity a value must keep (`1` integers, `0.01` cents). Positive.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        step: Option<f64>,
    },
    /// `<input type="url">`: `http`/`https` only, at most [`URL_MAX_LEN`] characters.
    Url {
        #[serde(default, skip_serializing_if = "String::is_empty")]
        placeholder: String,
    },
    /// `<input type="tel">`: digits, spaces and `+()-.`, at most [`TEL_MAX_LEN`].
    Tel {
        #[serde(default, skip_serializing_if = "String::is_empty")]
        placeholder: String,
    },
    /// `<input type="date">`, stored `YYYY-MM-DD`.
    Date {
        /// An ISO date (`YYYY-MM-DD`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        min: Option<String>,
        /// An ISO date, not before `min`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        max: Option<String>,
    },
    /// One checkbox: a yes/no. `required` means it must be ticked (consent).
    Checkbox {},
    /// A choice among fixed options.
    Choice {
        /// 1 to [`CHOICE_OPTIONS_MAX`] options, their values unique.
        options: Vec<ChoiceOption>,
        #[serde(default)]
        display: ChoiceDisplay,
        /// Several may be chosen: `select` and `checkboxes` only (and `checkboxes`
        /// always).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        multiple: bool,
        /// With `multiple`: the fewest that must be chosen.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        min_choices: Option<u32>,
        /// With `multiple`: the most that may be chosen.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        max_choices: Option<u32>,
    },
    /// Not rendered: the server stores `value` on every submission whatever is posted.
    Hidden {
        /// At most [`HIDDEN_VALUE_MAX`] characters.
        value: String,
    },
}

/// One option of a `choice` field.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ChoiceOption {
    /// What is posted and stored: `[A-Za-z0-9_-]{1,64}`, stable, unique in the field.
    pub value: String,
    /// What the visitor reads. Non-empty.
    pub label: String,
}

/// How a `choice` field shows its options.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChoiceDisplay {
    /// A `<select>`.
    #[default]
    Select,
    /// A group of radio buttons (one choice).
    Radios,
    /// A group of checkboxes (several choices).
    Checkboxes,
}

impl FieldControl {
    /// The control's `type` tag on the wire (`"text"`, `"choice"`, …).
    pub fn type_name(&self) -> &'static str {
        match self {
            FieldControl::Text { .. } => "text",
            FieldControl::Email { .. } => "email",
            FieldControl::Textarea { .. } => "textarea",
            FieldControl::Number { .. } => "number",
            FieldControl::Url { .. } => "url",
            FieldControl::Tel { .. } => "tel",
            FieldControl::Date { .. } => "date",
            FieldControl::Checkbox {} => "checkbox",
            FieldControl::Choice { .. } => "choice",
            FieldControl::Hidden { .. } => "hidden",
        }
    }

    /// The most characters a typed value of this control may have, for the controls a
    /// visitor types into; `None` for `checkbox`, `choice` and `hidden`.
    pub fn max_chars(&self) -> Option<u32> {
        match self {
            FieldControl::Text { max_len, .. } => Some(max_len.unwrap_or(TEXT_MAX_LEN_DEFAULT)),
            FieldControl::Textarea { max_len, .. } => {
                Some(max_len.unwrap_or(TEXTAREA_MAX_LEN_DEFAULT))
            }
            FieldControl::Email { .. } => Some(EMAIL_MAX_LEN),
            FieldControl::Url { .. } => Some(URL_MAX_LEN),
            FieldControl::Tel { .. } => Some(TEL_MAX_LEN),
            FieldControl::Number { .. } => Some(NUMBER_MAX_LEN),
            FieldControl::Date { .. } => Some(DATE_MAX_LEN),
            FieldControl::Checkbox {}
            | FieldControl::Choice { .. }
            | FieldControl::Hidden { .. } => None,
        }
    }

    /// The control with every default made explicit (a `text` field's `max_len`, a
    /// `textarea`'s), so two controls that behave the same compare equal. What a form
    /// definition records ([`crate::forms::DefinedField`]).
    pub fn normalized(&self) -> FieldControl {
        let mut control = self.clone();
        match &mut control {
            FieldControl::Text { max_len, .. } => {
                max_len.get_or_insert(TEXT_MAX_LEN_DEFAULT);
            }
            FieldControl::Textarea { max_len, .. } => {
                max_len.get_or_insert(TEXTAREA_MAX_LEN_DEFAULT);
            }
            _ => {}
        }
        control
    }
}

/// Whether `name` is a valid field name: `[a-z][a-z0-9_]{0,62}`, not starting with
/// [`RESERVED_FIELD_PREFIX`].
pub fn is_field_name(name: &str) -> bool {
    let mut bytes = name.bytes();
    matches!(bytes.next(), Some(b'a'..=b'z'))
        && name.len() <= FIELD_NAME_MAX
        && bytes.all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'_'))
        && !name.starts_with(RESERVED_FIELD_PREFIX)
}

/// Whether `value` is a valid choice option value: `[A-Za-z0-9_-]{1,64}`.
pub fn is_choice_value(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= CHOICE_VALUE_MAX
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// Whether `s` is an ISO calendar date, `YYYY-MM-DD`, that exists (leap years included).
pub fn is_iso_date(s: &str) -> bool {
    let b = s.as_bytes();
    if b.len() != 10 || b[4] != b'-' || b[7] != b'-' {
        return false;
    }
    let num = |r: std::ops::Range<usize>| -> Option<u32> {
        let part = &s[r];
        part.bytes()
            .all(|c| c.is_ascii_digit())
            .then(|| part.parse().ok())
            .flatten()
    };
    let (Some(y), Some(m), Some(d)) = (num(0..4), num(5..7), num(8..10)) else {
        return false;
    };
    let leap = (y % 4 == 0 && y % 100 != 0) || y % 400 == 0;
    let days = match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return false,
    };
    (1..=days).contains(&d)
}
