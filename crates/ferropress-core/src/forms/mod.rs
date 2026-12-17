//! Forms (`docs/design/forms.md`): the model core shares with every layer that handles
//! one.
//!
//! A form is its own entity, [`FORM_TYPE`], whose body is an ordinary block tree (prose,
//! layouts, `form_field` blocks and one `form_submit`), shown in posts, pages and widget
//! areas by a `form_embed` block (and, later, a `form` widget). This module holds what
//! core decides about it:
//!
//! - the store types and their fields ([`FORM_TYPE`], [`FORM_DEFINITION_TYPE`], …);
//! - the form's [`FormStatus`];
//! - its **definition** ([`DefinedField`], [`definition_of`]): the normalized list of
//!   fields a submission is validated against. Every change to it makes a new immutable
//!   `FormDefinition` version; a change to prose, layout or settings alone makes none;
//! - its settings ([`FormSettings`]), validated on every save;
//! - its actions and their deliveries ([`FormAction`], [`DeliveryState`],
//!   [`initial_deliveries`]): what the delivery worker in `ferropress-serve` runs after
//!   a submission is stored;
//! - what a rendered form posts and where ([`form_endpoint`], [`honeypot_name`], the
//!   reserved `fp_*` keys), shared by the renderer and intake;
//! - reading a post ([`PostedForm`]), checking it against the definition
//!   ([`validate_submission`]), and the [`Signal`]s behind its [`Verdict`].
//!
//! The body's own rules, the size budget included, are [`BlockTree::validate_form_body`]'s.
//! The writes (create, save, trash, restore, delete) are the form service's, in
//! `ferropress-serve`; the index of where each form is embedded is [`crate::form_usage`].

mod actions;
mod posted;
mod settings;
mod signals;
mod validate;
mod wire;

pub use actions::{
    ActionKind, DeliveryState, FormAction, PLUGIN_KIND_PREFIX, Verdict, WEBHOOK_KIND,
    WebhookConfig, delivery_key, initial_deliveries, parse_actions, webhook_secret_slot,
};

pub use posted::{PostedError, PostedForm};
pub use settings::{
    Antispam, CLOSED_MESSAGE_DEFAULT, EntityLink, FORM_MESSAGE_MAX, FormSettings, LinkKind,
    MIN_SECONDS_DEFAULT, MIN_SECONDS_MAX, RETENTION_DAYS_DEFAULT, RETENTION_DAYS_RANGE,
    RateOverrides, Retention, SUCCESS_MESSAGE_DEFAULT,
};
pub use signals::{Signal, verdict_of};
pub use validate::{CHECKBOX_TICKED, posted_values, validate_submission};
pub use wire::{
    FORM_ENDPOINT_PREFIX, FORMS_SCRIPT_PATH, FROM_KEY, FROM_MAX, HONEYPOT_MAX_LEN, HONEYPOT_PREFIX,
    TICKET_KEY, VERSION_KEY, form_endpoint, honeypot_name, safe_from_path,
};

use crate::block::{Block, BlockKind, BlockTree, FieldControl};

/// A form: its body, settings and actions ([`crate::form_usage`] says where it shows).
pub const FORM_TYPE: &str = "Form";
/// One immutable version of a form's field list, `key` `"<form uuid>:<version>"`.
pub const FORM_DEFINITION_TYPE: &str = "FormDefinition";
/// One stored submission: values keyed by field name, and the definition it was
/// validated against.
pub const FORM_SUBMISSION_TYPE: &str = "FormSubmission";
/// One action's delivery of one submission (`docs/design/forms.md`, 4.2).
pub const FORM_DELIVERY_TYPE: &str = "FormDelivery";
/// The form usage index: which forms each post, page or widget embeds
/// ([`crate::form_usage`]).
pub const FORM_USAGE_TYPE: &str = "FormUsage";

/// Every form store type. None of them may reach the change-feed hook bridge, which
/// hands changes to plugins with no capability (`docs/design/forms.md`, 4.3): a
/// submission's values are visitors' personal data.
pub const FORM_TYPES: [&str; 5] = [
    FORM_TYPE,
    FORM_DEFINITION_TYPE,
    FORM_SUBMISSION_TYPE,
    FORM_DELIVERY_TYPE,
    FORM_USAGE_TYPE,
];

/// The longest a form's title may be, in characters.
pub const FORM_TITLE_MAX: usize = 200;

/// Whether a form takes submissions. Being in the trash is separate (`trashed_at`), so a
/// form restored from the trash comes back open or closed as it was.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FormStatus {
    /// It takes submissions.
    Open,
    /// It renders with its fields disabled and its closed message, and intake answers
    /// closed.
    Closed,
}

impl FormStatus {
    /// The stored value (`open`, `closed`).
    pub fn as_str(self) -> &'static str {
        match self {
            FormStatus::Open => "open",
            FormStatus::Closed => "closed",
        }
    }

    /// The status a stored value names.
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "open" => Some(FormStatus::Open),
            "closed" => Some(FormStatus::Closed),
            _ => None,
        }
    }
}

/// One field of a form's definition: what a submission is validated against and stored
/// under, and what the inbox shows its values with.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct DefinedField {
    /// The machine name (the stored values' key).
    pub name: String,
    /// The label the visitor saw: the record of what a ticked consent box said.
    pub label: String,
    pub required: bool,
    /// The control with its defaults made explicit ([`FieldControl::normalized`]).
    pub control: FieldControl,
}

/// The definition of a form whose body is `tree`: its fields in document order (layouts
/// included), normalized. Help text, a hidden label and everything that isn't a field
/// are presentation, not part of it, so changing them makes no new version.
pub fn definition_of(tree: &BlockTree) -> Vec<DefinedField> {
    fn walk(block: &Block, out: &mut Vec<DefinedField>) {
        if let BlockKind::FormField {
            name,
            label,
            required,
            control,
            ..
        } = &block.kind
        {
            out.push(DefinedField {
                name: name.clone(),
                label: label.clone(),
                required: *required,
                control: control.normalized(),
            });
        }
        for child in &block.children {
            walk(child, out);
        }
    }
    let mut out = Vec::new();
    for block in &tree.blocks {
        walk(block, &mut out);
    }
    out
}

/// The `FormDefinition` key of a form's version `version`: `"<form uuid>:<version>"`.
pub fn definition_key(form_uuid: &str, version: u32) -> String {
    format!("{form_uuid}:{version}")
}

#[cfg(test)]
mod tests;
