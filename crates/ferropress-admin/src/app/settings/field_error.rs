//! A refused site-settings Save that names its field (the server's `field`, a setting key
//! such as `analytics.id`): the reason is shown under that field, as well as in the
//! screen's notice, which names the field by its label.
//!
//! The line is handed to the shared form as a [`FieldAside`], so the form's widget
//! dispatch stays the one in `ferropress-form-view`. A hidden row hides its line with it.

use rinch::prelude::*;

use ferropress_form_view::FieldAside;
use ferropress_render_form::{Field, FormSchema};

use super::super::api;

/// The field a refusal is about, and why.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct FieldError {
    pub(super) key: String,
    pub(super) message: String,
}

impl FieldError {
    /// The field error a refusal carries, if it names a field.
    pub(super) fn of(rejection: &api::Rejection) -> Option<Self> {
        rejection.field.as_ref().map(|key| FieldError {
            key: key.clone(),
            message: rejection.message.clone(),
        })
    }
}

/// The screen's notice for refusal `rejection`: its message, led by the label of the field
/// it names when `schema` has that field.
pub(super) fn notice(schema: Option<&FormSchema>, rejection: &api::Rejection) -> String {
    let label = rejection
        .field
        .as_deref()
        .and_then(|key| schema?.field(key))
        .map(|f| f.label.as_str());
    match label {
        Some(label) => format!("{label}: {}", rejection.message),
        None => rejection.message.clone(),
    }
}

/// A plugin or theme Save's failure as a [`api::SaveError`] naming no field.
pub(super) fn unattributed(error: api::ApiError) -> api::SaveError {
    match error {
        api::ApiError::Unauthorized => api::SaveError::Unauthorized,
        api::ApiError::Message(message) => api::SaveError::Rejected(api::Rejection {
            message,
            field: None,
        }),
    }
}

/// The id of field `key`'s error line.
fn line_id(key: &str) -> String {
    format!("seterr-{key}")
}

/// The [`FieldAside`] for the site settings form: under each field, the reason the last
/// Save was refused, while it names that field.
pub(super) fn error_aside(error: Signal<Option<FieldError>>) -> FieldAside {
    FieldAside::new(move |__scope, field, _state| Some(error_line(__scope, error, field)))
}

/// Field `field`'s error line, shown only while `error` names it.
fn error_line(
    __scope: &mut RenderScope,
    error: Signal<Option<FieldError>>,
    field: &Field,
) -> NodeHandle {
    let key = field.key.clone();
    let shown_key = key.clone();
    let text_key = key.clone();
    rsx! {
        p {
            id: line_id(&key),
            class: {move || {
                if error.with(|e| e.as_ref().is_some_and(|e| e.key == shown_key)) {
                    "seterr"
                } else {
                    "seterr is-hidden"
                }
            }},
            {move || error.with(|e| match e {
                Some(e) if e.key == text_key => e.message.clone(),
                _ => String::new(),
            })}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ferropress_render_form::schema_for_settings;

    fn rejection(field: Option<&str>) -> api::Rejection {
        api::Rejection {
            message: "not a Google Analytics 4 measurement ID".to_owned(),
            field: field.map(str::to_owned),
        }
    }

    #[test]
    fn a_refusal_naming_a_field_is_shown_on_it_and_named_by_its_label() {
        let r = rejection(Some("analytics.id"));
        assert_eq!(
            FieldError::of(&r),
            Some(FieldError {
                key: "analytics.id".to_owned(),
                message: r.message.clone(),
            })
        );
        let schema = schema_for_settings(&[]);
        assert_eq!(
            notice(Some(&schema), &r),
            "Measurement ID: not a Google Analytics 4 measurement ID"
        );
        // A key the form doesn't have, or no schema yet: the message alone.
        assert_eq!(notice(Some(&schema), &rejection(Some("nope"))), r.message);
        assert_eq!(notice(None, &r), r.message);
    }

    #[test]
    fn a_refusal_naming_no_field_marks_none() {
        let r = rejection(None);
        assert_eq!(FieldError::of(&r), None);
        assert_eq!(notice(Some(&schema_for_settings(&[])), &r), r.message);
        assert_eq!(
            unattributed(api::ApiError::Message("boom".to_owned())),
            api::SaveError::Rejected(api::Rejection {
                message: "boom".to_owned(),
                field: None,
            })
        );
        assert_eq!(
            unattributed(api::ApiError::Unauthorized),
            api::SaveError::Unauthorized
        );
    }
}
