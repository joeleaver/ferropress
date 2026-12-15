//! A form's size budget (`docs/design/forms.md`, 1.4 and 2.2): the limits every
//! submission is read with, and the worst-case body a form's fields allow, which must
//! fit them.
//!
//! Intake reads every form's body with the same caps, [`FORM_BODY_MAX`] bytes and
//! [`FORM_KEYS_MAX`] keys, whatever the form. Every form is checked on save to fit them
//! ([`form_body_worst_case`]), so input a form allows is never refused for its size.
//! The constants never go down: a lower one would refuse forms already saved (a test
//! pins them). Raising one is a release-notes change, like a block-schema bump.

use super::{Block, BlockKind, BlockTree, FieldControl};

/// The most bytes a form submission's body may have: 1 MiB.
pub const FORM_BODY_MAX: usize = 1_048_576;

/// The most keys a form submission may post: [`FORM_FIELDS_MAX`] fields, plus
/// [`FORM_CHOICE_OPTIONS_MAX`] options (a multiple choice posts one key per option
/// chosen), plus 12 reserved and challenge keys.
pub const FORM_KEYS_MAX: usize = 1_112;

/// The bytes of [`FORM_BODY_MAX`] kept for the reserved `fp_*` keys a rendered form posts
/// besides its fields, and a challenge plugin's keys: 32 KiB.
pub const FORM_RESERVED_MAX: usize = 32_768;

/// The most fields one form may have.
pub const FORM_FIELDS_MAX: usize = 100;

/// The most `choice` options one form may have, over all its fields.
pub const FORM_CHOICE_OPTIONS_MAX: usize = 1_000;

/// The bytes one character of a typed value can take posted: a 4-byte UTF-8 character
/// percent-encodes to 12 (a newline, posted `%0D%0A`, to 6).
const BYTES_PER_CHAR: usize = 12;

/// The bytes a single `choice` value can take posted.
const CHOICE_VALUE_BYTES: usize = 64;

/// The bytes a `checkbox` value takes posted (`on`).
const CHECKBOX_VALUE_BYTES: usize = 2;

/// What one field can add to a submission's body at most.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FieldCost {
    /// The field's machine name.
    pub name: String,
    /// Its control's type (`"textarea"`, …).
    pub control: &'static str,
    /// The most characters it takes, for a typed control.
    pub max_chars: Option<u32>,
    /// The most bytes it adds to the body, its key and separators included.
    pub bytes: usize,
}

/// A form body's worst case: every field filled to its limit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormBodyBudget {
    /// Each field's cost, in document order (hidden fields, which are not rendered and
    /// post nothing, cost 0).
    pub fields: Vec<FieldCost>,
    /// The sum of [`Self::fields`].
    pub fields_bytes: usize,
    /// [`FORM_RESERVED_MAX`].
    pub reserved_bytes: usize,
}

impl FormBodyBudget {
    /// The whole worst-case body.
    pub fn total(&self) -> usize {
        self.fields_bytes + self.reserved_bytes
    }

    /// Whether it fits [`FORM_BODY_MAX`].
    pub fn fits(&self) -> bool {
        self.total() <= FORM_BODY_MAX
    }

    /// The error a save shows when the form doesn't fit: the total, the limit, and the
    /// biggest fields (at most three), so the author knows what to shorten.
    pub fn overflow_message(&self) -> String {
        let mut biggest: Vec<&FieldCost> = self.fields.iter().filter(|f| f.bytes > 0).collect();
        biggest.sort_by_key(|f| std::cmp::Reverse(f.bytes));
        let largest = biggest
            .iter()
            .take(3)
            .map(|f| match f.max_chars {
                Some(chars) => format!(
                    "{} ({}, {} characters, {} bytes)",
                    f.name,
                    f.control,
                    group(chars as usize),
                    group(f.bytes)
                ),
                None => format!("{} ({}, {} bytes)", f.name, f.control, group(f.bytes)),
            })
            .collect::<Vec<_>>()
            .join(", ");
        format!(
            "Filled to their maximum lengths, this form's body comes to {} bytes (fields {}, \
             reserved keys {}); the limit is {}. Largest: {largest}. Lower a maximum length or \
             remove a field.",
            group(self.total()),
            group(self.fields_bytes),
            group(self.reserved_bytes),
            group(FORM_BODY_MAX),
        )
    }
}

/// `n` with thousands separators (`1,048,576`).
fn group(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// The worst-case body of a form whose body is `tree`, every field filled to its limit
/// (`docs/design/forms.md`, 1.4). For each field: its `name` plus `=` and `&`, plus its
/// value at most: [`BYTES_PER_CHAR`] per character of its maximum length for a typed
/// control, 64 bytes for a single `choice`, one `name=value&` per option for a multiple
/// one, 2 for a `checkbox`, and nothing for a `hidden` field. Plus [`FORM_RESERVED_MAX`].
///
/// Intake's tests share this function, so the save rule and the limit intake reads with
/// can't drift apart.
pub fn form_body_worst_case(tree: &BlockTree) -> FormBodyBudget {
    let mut fields = Vec::new();
    for block in &tree.blocks {
        collect(block, &mut fields);
    }
    FormBodyBudget {
        fields_bytes: fields.iter().map(|f| f.bytes).sum(),
        fields,
        reserved_bytes: FORM_RESERVED_MAX,
    }
}

fn collect(block: &Block, out: &mut Vec<FieldCost>) {
    if let BlockKind::FormField { name, control, .. } = &block.kind {
        out.push(field_cost(name, control));
    }
    for child in &block.children {
        collect(child, out);
    }
}

fn field_cost(name: &str, control: &FieldControl) -> FieldCost {
    // `name=` and `&`: field names never need percent-encoding.
    let key = name.len() + 2;
    let bytes = match control {
        FieldControl::Hidden { .. } => 0,
        FieldControl::Checkbox {} => key + CHECKBOX_VALUE_BYTES,
        FieldControl::Choice {
            options, multiple, ..
        } => {
            if *multiple {
                // Option values are `[A-Za-z0-9_-]`, posted as they are.
                options.iter().map(|o| key + o.value.len()).sum()
            } else {
                key + CHOICE_VALUE_BYTES
            }
        }
        typed => key + BYTES_PER_CHAR * typed.max_chars().unwrap_or(0) as usize,
    };
    FieldCost {
        name: name.to_owned(),
        control: control.type_name(),
        max_chars: control.max_chars(),
        bytes,
    }
}
