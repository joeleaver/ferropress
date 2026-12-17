//! The form service (`docs/design/forms.md`): every write of a form goes through here, so
//! no path skips the form's rules.
//!
//! - [`create_form`] and [`save_form`] check the body with
//!   [`BlockTree::validate_form_body`] (the size budget included) and the settings with
//!   [`FormSettings::validate`], and derive the form's definition. A save whose fields
//!   differ from the latest `FormDefinition` writes the next version **in the same
//!   transaction** as the form; a change to prose, layout or settings alone makes none.
//!   Every save is guarded on the form's `rev`, so a stale editor can't overwrite a newer
//!   save.
//! - [`trash_form`] and [`restore_form`] move a form in and out of the trash, keeping its
//!   status. A form in the trash can't be edited.
//! - [`delete_form`] deletes a form for good: only from the trash, and never while a post,
//!   page or widget embeds it (the store refuses it too: the form usage index,
//!   [`ferropress_core::form_usage`]). Its definitions, submissions and deliveries go with
//!   it.
//!
//! Actions (`Form.actions`) are not written here: they need `ManageFormActions`, and only
//! the actions service writes them. Nothing here checks the caller's capabilities either:
//! the admin and MCP layers do (`ManageForms`), as for every other service.
//!
//! A form's body may hold images, so a form is a media holder like a post: every create
//! and save writes its media usage set in the same transaction as the row
//! ([`ferropress_core::media_usage`], `HolderKind::Form`), a body adding media that does
//! not exist is refused (`MissingMedia`), and media a form shows can't be deleted.
//!
//! Where forms are embedded is kept by the post and page saves themselves, in the same
//! transaction as the holder ([`ferropress_core::media_usage::update_holder`] keeps both
//! indexes); [`embedded_in`] reads it.
//!
//! A visitor's post is checked and stored by [`submit`] ([`intake`]), the only writer of
//! submissions; the HTTP layer has already decided the request may be read at all.
//!
//! After a submission is stored, its actions run from the delivery queue
//! ([`delivery`]: the worker with its leases, retries and logs, and the owner's
//! controls), core's own action being the signed [`webhook`]. The [`retention`] sweep
//! deletes what each form no longer keeps.

pub mod delivery;
mod embed;
pub mod intake;
mod record;
pub mod retention;
mod service;
pub mod webhook;

pub use embed::embedded_forms;
pub use intake::{Intake, filled_form, submit};

/// The forms enhancer, served at [`ferropress_core::forms::FORMS_SCRIPT_PATH`]: plain
/// JavaScript that submits a form with `fetch` and shows the answer in place
/// (`docs/design/forms.md`, 2.6). Every form works without it.
pub const FORMS_SCRIPT: &str = include_str!("forms.js");
/// The enhancer's `Content-Type`.
pub const FORMS_SCRIPT_CONTENT_TYPE: &str = "text/javascript; charset=utf-8";

pub use record::{FormInput, FormRecord, StoredDefinition};
pub use service::{
    create_form, definition, delete_form, embedded_in, get_form, latest_definition, list_forms,
    restore_form, save_form, submission_count, trash_form,
};

use ferropress_core::error::CoreError;
use ferropress_core::media_usage::MediaRefs;

/// Why a form service call was refused.
#[derive(Debug, thiserror::Error)]
pub enum FormError {
    /// No form has this uuid.
    #[error("no such form: {0}")]
    NotFound(String),
    /// The input breaks a rule (the message says which, for the author).
    #[error("{0}")]
    Invalid(String),
    /// The body adds media that does not exist. Nothing was written.
    #[error("no such media: {}", .0.describe())]
    MissingMedia(MediaRefs),
    /// The form was saved since the caller read it.
    #[error("the form changed since you read it (rev {expected}); it is now rev {current}")]
    Stale { expected: u64, current: u64 },
    /// The form is in the trash: restore it first.
    #[error("the form is in the trash; restore it to edit it")]
    Trashed,
    /// Only a form in the trash can be deleted for good.
    #[error("only a form in the trash can be deleted permanently")]
    NotTrashed,
    /// Posts, pages or widgets still embed it.
    #[error("the form is still embedded in {0}; remove it from them first")]
    Embedded(String),
    /// The store failed.
    #[error(transparent)]
    Store(CoreError),
}

impl From<CoreError> for FormError {
    fn from(e: CoreError) -> Self {
        match e {
            CoreError::Validation(msg) => FormError::Invalid(msg),
            other => FormError::Store(other),
        }
    }
}

#[cfg(test)]
mod intake_tests;
#[cfg(test)]
mod test_support;
#[cfg(test)]
mod tests;
