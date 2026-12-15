//! Edits the admin's form cards make to the form blocks a [`Figures`](crate::Figures)
//! store holds (`docs/design/forms.md`, 1.2 and 1.6): a new field, submit button or
//! embed, and each change to a field, checked against the rules
//! `BlockTree::validate_form_body` enforces on save, so a card refuses what a save
//! would refuse, at the input the author is typing in.
//!
//! Each edit takes the block as it is held and returns an edited copy (the card holds
//! it under a new key: one undo step), or why the input can't be kept.
//!
//! A field's machine `name` is proposed from its label when the field is made, and
//! follows the label only while the field is new to the form (never saved) and its
//! name is still the proposed one: a saved field keeps its name whatever its label
//! becomes, so its stored values stay one column.

use ferropress_core::block::{
    Block, BlockKind, ChoiceDisplay, ChoiceOption, FIELD_LABEL_MAX, FIELD_NAME_MAX, FieldControl,
    RESERVED_FIELD_PREFIX,
};

use crate::from_doc::new_block;

mod edit;

use edit::at_most;
pub use edit::{FieldEdit, edit_field};

/// The label of a new submit button.
pub const SUBMIT_LABEL_DEFAULT: &str = "Send";

/// The kinds of field an author picks from, in the order the menus list them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FieldType {
    Text,
    Email,
    Textarea,
    Number,
    Url,
    Tel,
    Date,
    Checkbox,
    Choice,
    Hidden,
}

impl FieldType {
    /// Every kind, in menu order.
    pub const ALL: [FieldType; 10] = [
        FieldType::Text,
        FieldType::Email,
        FieldType::Textarea,
        FieldType::Number,
        FieldType::Url,
        FieldType::Tel,
        FieldType::Date,
        FieldType::Checkbox,
        FieldType::Choice,
        FieldType::Hidden,
    ];

    /// What the author reads for it.
    pub fn label(self) -> &'static str {
        match self {
            FieldType::Text => "Text",
            FieldType::Email => "Email",
            FieldType::Textarea => "Message",
            FieldType::Number => "Number",
            FieldType::Url => "Link",
            FieldType::Tel => "Phone",
            FieldType::Date => "Date",
            FieldType::Checkbox => "Checkbox",
            FieldType::Choice => "Choice",
            FieldType::Hidden => "Hidden",
        }
    }

    /// The label a new field of this kind starts with.
    pub fn default_label(self) -> &'static str {
        match self {
            FieldType::Text => "Name",
            FieldType::Email => "Email",
            FieldType::Textarea => "Message",
            FieldType::Number => "Number",
            FieldType::Url => "Website",
            FieldType::Tel => "Phone",
            FieldType::Date => "Date",
            FieldType::Checkbox => "I agree",
            FieldType::Choice => "Choose one",
            FieldType::Hidden => "Source",
        }
    }

    /// The kind `control` is.
    pub fn of(control: &FieldControl) -> FieldType {
        match control {
            FieldControl::Text { .. } => FieldType::Text,
            FieldControl::Email { .. } => FieldType::Email,
            FieldControl::Textarea { .. } => FieldType::Textarea,
            FieldControl::Number { .. } => FieldType::Number,
            FieldControl::Url { .. } => FieldType::Url,
            FieldControl::Tel { .. } => FieldType::Tel,
            FieldControl::Date { .. } => FieldType::Date,
            FieldControl::Checkbox {} => FieldType::Checkbox,
            FieldControl::Choice { .. } => FieldType::Choice,
            FieldControl::Hidden { .. } => FieldType::Hidden,
        }
    }

    /// A control of this kind with nothing set but what it needs, keeping
    /// `placeholder` where the kind has one.
    pub fn control(self, placeholder: String) -> FieldControl {
        match self {
            FieldType::Text => FieldControl::Text {
                placeholder,
                min_len: None,
                max_len: None,
                autocomplete: None,
            },
            FieldType::Email => FieldControl::Email { placeholder },
            FieldType::Textarea => FieldControl::Textarea {
                placeholder,
                rows: None,
                min_len: None,
                max_len: None,
            },
            FieldType::Number => FieldControl::Number {
                min: None,
                max: None,
                step: None,
            },
            FieldType::Url => FieldControl::Url { placeholder },
            FieldType::Tel => FieldControl::Tel { placeholder },
            FieldType::Date => FieldControl::Date {
                min: None,
                max: None,
            },
            FieldType::Checkbox => FieldControl::Checkbox {},
            FieldType::Choice => FieldControl::Choice {
                options: vec![option(1), option(2)],
                display: ChoiceDisplay::Select,
                multiple: false,
                min_choices: None,
                max_choices: None,
            },
            FieldType::Hidden => FieldControl::Hidden {
                value: String::new(),
            },
        }
    }
}

/// The `n`th option a new choice field (or Add an option) makes.
fn option(n: usize) -> ChoiceOption {
    ChoiceOption {
        value: format!("option_{n}"),
        label: format!("Option {n}"),
    }
}

/// How a choice field shows its options, as the author picks it: a choice's
/// `display` and `multiple` together.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChoiceShape {
    /// A list, one chosen.
    List,
    /// A list, several chosen.
    ListMany,
    /// Radio buttons, one chosen.
    Buttons,
    /// Checkboxes, several chosen.
    Boxes,
}

impl ChoiceShape {
    pub const ALL: [ChoiceShape; 4] = [
        ChoiceShape::List,
        ChoiceShape::ListMany,
        ChoiceShape::Buttons,
        ChoiceShape::Boxes,
    ];

    pub fn label(self) -> &'static str {
        match self {
            ChoiceShape::List => "A list, pick one",
            ChoiceShape::ListMany => "A list, pick several",
            ChoiceShape::Buttons => "Buttons, pick one",
            ChoiceShape::Boxes => "Boxes, pick several",
        }
    }

    /// The shape a choice's `display` and `multiple` make.
    pub fn of(display: ChoiceDisplay, multiple: bool) -> ChoiceShape {
        match (display, multiple) {
            (ChoiceDisplay::Select, false) => ChoiceShape::List,
            (ChoiceDisplay::Select, true) => ChoiceShape::ListMany,
            (ChoiceDisplay::Radios, _) => ChoiceShape::Buttons,
            (ChoiceDisplay::Checkboxes, _) => ChoiceShape::Boxes,
        }
    }

    fn parts(self) -> (ChoiceDisplay, bool) {
        match self {
            ChoiceShape::List => (ChoiceDisplay::Select, false),
            ChoiceShape::ListMany => (ChoiceDisplay::Select, true),
            ChoiceShape::Buttons => (ChoiceDisplay::Radios, false),
            ChoiceShape::Boxes => (ChoiceDisplay::Checkboxes, true),
        }
    }
}

/// A machine name for a field labelled `label`, not among `taken`: the label's
/// ASCII letters and digits, lower-cased, runs of anything else made one `_`;
/// `field` when nothing is left, `field_` before one that would start with a digit or
/// the reserved prefix; `_2`, `_3`, … after one already taken.
pub fn propose_name(label: &str, taken: &[String]) -> String {
    let mut base = String::new();
    for c in label.chars() {
        if c.is_ascii_alphanumeric() {
            base.push(c.to_ascii_lowercase());
        } else if !base.is_empty() && !base.ends_with('_') {
            base.push('_');
        }
    }
    let mut base = base.trim_end_matches('_').to_owned();
    if base.is_empty() {
        base = "field".to_owned();
    } else if base.starts_with(|c: char| c.is_ascii_digit())
        || base.starts_with(RESERVED_FIELD_PREFIX)
    {
        base = format!("field_{base}");
    }
    // Room for a `_NNN` suffix within the most a name may be.
    base.truncate(FIELD_NAME_MAX - 4);
    let base = base.trim_end_matches('_').to_owned();
    if !taken.contains(&base) {
        return base;
    }
    (2..)
        .map(|n| format!("{base}_{n}"))
        .find(|name| !taken.contains(name))
        .unwrap_or(base)
}

/// Whether `name` is still what [`propose_name`] made of `label` (with or without a
/// number to keep it apart from another field's).
pub fn name_follows_label(name: &str, label: &str) -> bool {
    let base = propose_name(label, &[]);
    name == base
        || name
            .strip_prefix(base.as_str())
            .and_then(|rest| rest.strip_prefix('_'))
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// The names of every field in `blocks`, layouts' cells included, in order.
pub fn field_names(blocks: &[Block]) -> Vec<String> {
    let mut names = Vec::new();
    for block in blocks {
        if let BlockKind::FormField { name, .. } = &block.kind {
            names.push(name.clone());
        }
        names.extend(field_names(&block.children));
    }
    names
}

/// The control type (`text`, `choice`, …) of every field in `blocks`, by name.
pub fn field_types(blocks: &[Block]) -> Vec<(String, &'static str)> {
    let mut types = Vec::new();
    for block in blocks {
        if let BlockKind::FormField { name, control, .. } = &block.kind {
            types.push((name.clone(), control.type_name()));
        }
        types.extend(field_types(&block.children));
    }
    types
}

/// A new field of kind `ty`, its label the kind's default and its name proposed from
/// it, apart from `taken`.
pub fn new_field(ty: FieldType, taken: &[String]) -> Block {
    let label = ty.default_label();
    new_block(
        BlockKind::FormField {
            name: propose_name(label, taken),
            label: label.to_owned(),
            label_hidden: false,
            help: String::new(),
            required: false,
            control: ty.control(String::new()),
        },
        Vec::new(),
    )
}

/// A new submit button.
pub fn new_submit() -> Block {
    new_block(
        BlockKind::FormSubmit {
            label: SUBMIT_LABEL_DEFAULT.to_owned(),
        },
        Vec::new(),
    )
}

/// A new embed of the form `uuid`.
pub fn new_embed(uuid: &str) -> Block {
    new_block(
        BlockKind::FormEmbed {
            form: uuid.to_owned(),
        },
        Vec::new(),
    )
}

/// A field's settings as its card shows them. Numbers are text, as typed (empty: not
/// set).
#[derive(Clone, Debug, PartialEq)]
pub struct FieldView {
    pub name: String,
    pub label: String,
    pub label_hidden: bool,
    pub help: String,
    pub required: bool,
    pub ty: FieldType,
    /// The kind has a placeholder.
    pub has_placeholder: bool,
    pub placeholder: String,
    /// The kind's length is set by the author (`text`, `textarea`).
    pub has_max_len: bool,
    pub max_len: String,
    pub rows: String,
    pub min: String,
    pub max: String,
    pub step: String,
    pub shape: ChoiceShape,
    pub options: Vec<ChoiceOption>,
    pub hidden_value: String,
}

fn text_of<T: ToString>(value: &Option<T>) -> String {
    value.as_ref().map(ToString::to_string).unwrap_or_default()
}

/// `block`'s field settings, or `None` when it isn't a field.
pub fn field_view(block: &Block) -> Option<FieldView> {
    let BlockKind::FormField {
        name,
        label,
        label_hidden,
        help,
        required,
        control,
    } = &block.kind
    else {
        return None;
    };
    let mut view = FieldView {
        name: name.clone(),
        label: label.clone(),
        label_hidden: *label_hidden,
        help: help.clone(),
        required: *required,
        ty: FieldType::of(control),
        has_placeholder: false,
        placeholder: String::new(),
        has_max_len: false,
        max_len: String::new(),
        rows: String::new(),
        min: String::new(),
        max: String::new(),
        step: String::new(),
        shape: ChoiceShape::List,
        options: Vec::new(),
        hidden_value: String::new(),
    };
    match control {
        FieldControl::Text {
            placeholder,
            max_len,
            ..
        } => {
            (view.has_placeholder, view.placeholder) = (true, placeholder.clone());
            (view.has_max_len, view.max_len) = (true, text_of(max_len));
        }
        FieldControl::Textarea {
            placeholder,
            rows,
            max_len,
            ..
        } => {
            (view.has_placeholder, view.placeholder) = (true, placeholder.clone());
            (view.has_max_len, view.max_len) = (true, text_of(max_len));
            view.rows = text_of(rows);
        }
        FieldControl::Email { placeholder }
        | FieldControl::Url { placeholder }
        | FieldControl::Tel { placeholder } => {
            (view.has_placeholder, view.placeholder) = (true, placeholder.clone());
        }
        FieldControl::Number { min, max, step } => {
            (view.min, view.max, view.step) = (text_of(min), text_of(max), text_of(step));
        }
        FieldControl::Date { min, max } => {
            (view.min, view.max) = (text_of(min), text_of(max));
        }
        FieldControl::Checkbox {} => {}
        FieldControl::Choice {
            options,
            display,
            multiple,
            ..
        } => {
            view.shape = ChoiceShape::of(*display, *multiple);
            view.options = options.clone();
        }
        FieldControl::Hidden { value } => view.hidden_value = value.clone(),
    }
    Some(view)
}

/// A submit button's label, or `None` when `block` isn't one.
pub fn submit_label(block: &Block) -> Option<String> {
    match &block.kind {
        BlockKind::FormSubmit { label } => Some(label.clone()),
        _ => None,
    }
}

/// Relabel the submit button `block`.
pub fn edit_submit(block: &Block, label: String) -> Result<Block, String> {
    if !matches!(block.kind, BlockKind::FormSubmit { .. }) {
        return Err("This block isn\u{2019}t a submit button.".to_owned());
    }
    if label.trim().is_empty() {
        return Err("A submit button needs a label.".to_owned());
    }
    at_most("label", &label, FIELD_LABEL_MAX)?;
    let mut out = block.clone();
    out.kind = BlockKind::FormSubmit { label };
    Ok(out)
}

/// The form an embed `block` shows, or `None` when it isn't one.
pub fn embedded_form(block: &Block) -> Option<String> {
    match &block.kind {
        BlockKind::FormEmbed { form } => Some(form.clone()),
        _ => None,
    }
}

/// Point the embed `block` at the form `uuid`.
pub fn change_embed(block: &Block, uuid: &str) -> Result<Block, String> {
    if !matches!(block.kind, BlockKind::FormEmbed { .. }) {
        return Err("This block isn\u{2019}t a form.".to_owned());
    }
    let mut out = block.clone();
    out.kind = BlockKind::FormEmbed {
        form: uuid.to_owned(),
    };
    Ok(out)
}
