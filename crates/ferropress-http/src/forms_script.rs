//! `GET /_fp/forms.js`: the forms enhancer ([`ferropress_serve::forms::FORMS_SCRIPT`]),
//! which every page with an embedded form loads as a module script. Public, mounted on every
//! deployment, and answered with conditional-GET headers like the other public documents:
//! the script changes only with a release, so a revalidation costs a `304`.

use axum::http::HeaderMap;
use axum::response::Response;

use ferropress_serve::forms::{FORMS_SCRIPT, FORMS_SCRIPT_CONTENT_TYPE};

use crate::public_doc;

/// `GET /_fp/forms.js`.
pub(crate) async fn forms_script(headers: HeaderMap) -> Response {
    public_doc::respond(&headers, FORMS_SCRIPT_CONTENT_TYPE, FORMS_SCRIPT.to_owned())
}

#[cfg(test)]
mod tests {
    use axum::body::Body;
    use axum::http::{Request, StatusCode, header};
    use tower::ServiceExt;

    use crate::router;
    use crate::tests::boot_state;

    #[tokio::test]
    async fn the_enhancer_is_served_as_javascript_and_revalidates() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let (_store, state) = boot_state(tmp.path());
        let response = router(state.clone())
            .oneshot(
                Request::builder()
                    .uri(ferropress_core::forms::FORMS_SCRIPT_PATH)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response.headers()[header::CONTENT_TYPE],
            "text/javascript; charset=utf-8"
        );
        let etag = response.headers()[header::ETAG].clone();
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        assert_eq!(body, ferropress_serve::forms::FORMS_SCRIPT.as_bytes());

        let again = router(state)
            .oneshot(
                Request::builder()
                    .uri(ferropress_core::forms::FORMS_SCRIPT_PATH)
                    .header(header::IF_NONE_MATCH, etag)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(again.status(), StatusCode::NOT_MODIFIED);
    }
}
