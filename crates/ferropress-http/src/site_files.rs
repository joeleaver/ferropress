//! Serving site files: a request whose path is a site file's
//! (`ferropress_core::site_files`) is answered with its bytes, before anything else the
//! page fallback answers.
//!
//! The file's path was claimed when it was uploaded (the admin service refuses a path the
//! site answers itself, that content, an archive, a manual redirect or an old media path
//! holds, and the content, redirect and media-alias writes refuse a site file's path in
//! turn), so asking the site-file table first hides nothing. Content written outside the
//! admin (a plugin, the CLI) doesn't check, and there the file wins.
//!
//! ## Headers
//!
//! * `Content-Type`: from the path's extension, never from the bytes.
//! * `X-Content-Type-Options: nosniff`: a browser never treats the bytes as another type.
//! * `ETag`: the strong SHA-256 of the bytes; `If-None-Match` answers `304`.
//! * `Cache-Control: public, no-cache`: a file can be replaced at the same URL, so every
//!   cache revalidates before reuse (a cheap `304` while it is unchanged), and a
//!   replacement is seen at once.
//!
//! No `Content-Security-Policy` is added: an HTML or SVG file runs as uploaded, on the
//! site's origin, which is why only Administrators may upload one (the theme-editing
//! trust). A file that wants a policy carries its own `<meta http-equiv>`.

use axum::body::Body;
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::response::{IntoResponse, Response};

use ferropress_core::error::CoreError;
use ferropress_core::ports::BlobKey;
use ferropress_serve::SiteFileEntry;

use crate::AppState;

/// The cache policy of every site file (module docs).
const CACHE_CONTROL: &str = "public, no-cache";

/// Answer a `GET` or `HEAD` for the site file `file`, served at `path`.
pub(crate) async fn serve(
    state: &AppState,
    method: &Method,
    headers: &HeaderMap,
    path: &str,
    file: SiteFileEntry,
) -> Response {
    let etag = file.etag();
    let mut response = if crate::theme_assets::if_none_match(headers, &etag) {
        StatusCode::NOT_MODIFIED.into_response()
    } else {
        // A HEAD reads nothing: its headers come from the table.
        let bytes = if *method == Method::HEAD {
            Ok(Vec::new())
        } else {
            state.blobs.get(&BlobKey(file.blob_key.clone())).await
        };
        match bytes {
            Ok(bytes) => {
                let mut response = Response::new(Body::from(bytes));
                let out = response.headers_mut();
                out.insert(
                    header::CONTENT_TYPE,
                    HeaderValue::from_static(file.content_type),
                );
                if *method == Method::HEAD {
                    out.insert(header::CONTENT_LENGTH, HeaderValue::from(file.byte_size));
                }
                response
            }
            // The row names bytes the blob store doesn't hold (deleted between the table's
            // reload and this read): nothing to serve.
            Err(CoreError::NotFound { .. }) => {
                return crate::error_pages::page_not_found(state, path).await;
            }
            Err(e) => {
                tracing::error!(%path, error = %e, "site file serve failed");
                return crate::error_pages::page_server_error(state);
            }
        }
    };
    let out = response.headers_mut();
    out.insert(
        header::ETAG,
        HeaderValue::from_str(&etag).expect("an ETag is quoted hex"),
    );
    out.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static(CACHE_CONTROL),
    );
    out.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    response
}
