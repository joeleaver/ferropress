//! Core's own page scripts, which a page loads as module scripts only when it shows what
//! they serve:
//! * `GET /_fp/forms.js`: the forms enhancer ([`ferropress_serve::forms::FORMS_SCRIPT`]), for
//!   a page with an embedded form;
//! * `GET /_fp/enlarge.js`: the enlarge-on-click overlay
//!   ([`ferropress_serve::enlarge::ENLARGE_SCRIPT`]), for a page with a picture that enlarges.
//!
//! Public, mounted on every deployment, and answered with conditional-GET headers like the
//! other public documents: a script changes only with a release, so a revalidation costs a
//! `304`.

use axum::http::HeaderMap;
use axum::response::Response;

use ferropress_serve::enlarge::{ENLARGE_SCRIPT, ENLARGE_SCRIPT_CONTENT_TYPE};
use ferropress_serve::forms::{FORMS_SCRIPT, FORMS_SCRIPT_CONTENT_TYPE};

use crate::public_doc;

/// `GET /_fp/forms.js`.
pub(crate) async fn forms_script(headers: HeaderMap) -> Response {
    public_doc::respond(&headers, FORMS_SCRIPT_CONTENT_TYPE, FORMS_SCRIPT.to_owned())
}

/// `GET /_fp/enlarge.js`.
pub(crate) async fn enlarge_script(headers: HeaderMap) -> Response {
    public_doc::respond(
        &headers,
        ENLARGE_SCRIPT_CONTENT_TYPE,
        ENLARGE_SCRIPT.to_owned(),
    )
}

#[cfg(test)]
mod tests {
    use axum::body::Body;
    use axum::http::{Request, StatusCode, header};
    use tower::ServiceExt;

    use crate::router;
    use crate::tests::boot_state;

    /// `path` answers with `script` as JavaScript, and a revalidation with its ETag is a `304`.
    async fn served_as_javascript(path: &str, script: &str) {
        let tmp = tempfile::tempdir().expect("tempdir");
        let (_store, state) = boot_state(tmp.path());
        let response = router(state.clone())
            .oneshot(Request::builder().uri(path).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK, "{path}");
        assert_eq!(
            response.headers()[header::CONTENT_TYPE],
            "text/javascript; charset=utf-8"
        );
        let etag = response.headers()[header::ETAG].clone();
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        assert_eq!(body, script.as_bytes());

        let again = router(state)
            .oneshot(
                Request::builder()
                    .uri(path)
                    .header(header::IF_NONE_MATCH, etag)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(again.status(), StatusCode::NOT_MODIFIED, "{path}");
    }

    #[tokio::test]
    async fn the_enhancer_is_served_as_javascript_and_revalidates() {
        served_as_javascript(
            ferropress_core::forms::FORMS_SCRIPT_PATH,
            ferropress_serve::forms::FORMS_SCRIPT,
        )
        .await;
    }

    #[tokio::test]
    async fn the_enlarge_overlay_is_served_as_javascript_and_revalidates() {
        served_as_javascript(
            ferropress_core::ENLARGE_SCRIPT_PATH,
            ferropress_serve::enlarge::ENLARGE_SCRIPT,
        )
        .await;
    }
}
