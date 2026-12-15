//! A form service refusal as the admin API (and MCP) answers it.

use ferropress_serve::forms::FormError;

use super::super::AdminError;

impl From<FormError> for AdminError {
    fn from(e: FormError) -> Self {
        match e {
            FormError::NotFound(what) => AdminError::NotFoundBecause(format!("no such {what}")),
            // The rule's own words, for the author.
            FormError::Invalid(msg) => AdminError::BadRequest(msg),
            // An image in the body that doesn't exist: the author's input, so a 400, on
            // the body like a post's.
            e @ FormError::MissingMedia(_) => {
                AdminError::BadRequest(e.to_string()).on_field("body")
            }
            e @ FormError::Stale { .. } => AdminError::Conflict(e.to_string()).on_field("rev"),
            e @ (FormError::Trashed | FormError::NotTrashed | FormError::Embedded(_)) => {
                AdminError::Conflict(e.to_string())
            }
            FormError::Store(e) => AdminError::Internal(e),
        }
    }
}

#[cfg(test)]
mod tests {
    use axum::http::StatusCode;
    use ferropress_core::media_usage::MediaRefs;

    use super::*;

    fn status(e: FormError) -> (StatusCode, Option<String>) {
        let (field, _, error) = AdminError::from(e).into_parts();
        (error.status_and_message().0, field.map(|f| f.to_string()))
    }

    #[test]
    fn each_refusal_has_its_status() {
        assert_eq!(
            status(FormError::NotFound("form x".into())).0,
            StatusCode::NOT_FOUND
        );
        assert_eq!(
            status(FormError::Invalid("bad".into())).0,
            StatusCode::BAD_REQUEST
        );
        assert_eq!(
            status(FormError::MissingMedia(MediaRefs::default())),
            (StatusCode::BAD_REQUEST, Some("body".to_owned()))
        );
        assert_eq!(
            status(FormError::Stale {
                expected: 1,
                current: 2
            }),
            (StatusCode::CONFLICT, Some("rev".to_owned()))
        );
        for e in [
            FormError::Trashed,
            FormError::NotTrashed,
            FormError::Embedded("post #1".into()),
        ] {
            assert_eq!(status(e).0, StatusCode::CONFLICT);
        }
    }
}
