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
///
/// `file` comes from the live table, which trails the store by a feed reload. A replace
/// deletes the old bytes as soon as the row points at the new ones, so in that window the
/// table names bytes that are gone: then the row is read again from the store and the
/// current file is served. The URL answers with the old file until the replace commits and
/// the new one after, never "not found".
pub(crate) async fn serve(
    state: &AppState,
    method: &Method,
    headers: &HeaderMap,
    path: &str,
    file: SiteFileEntry,
) -> Response {
    let mut file = file;
    let mut reread = false;
    loop {
        let etag = file.etag();
        let not_modified = crate::theme_assets::if_none_match(headers, &etag);
        match read(state, method, not_modified, &file).await {
            Ok(Some(bytes)) => return respond(method, not_modified, &file, &etag, bytes),
            Ok(None) if !reread => {
                reread = true;
                match ferropress_serve::load_site_file_at(&state.store, path).await {
                    Ok(Some(current)) if current.blob_key != file.blob_key => file = current,
                    // Deleted, or the same bytes and they are gone: nothing to serve.
                    Ok(_) => return crate::error_pages::page_not_found(state, path).await,
                    Err(e) => return server_error(state, path, &e),
                }
            }
            Ok(None) => return crate::error_pages::page_not_found(state, path).await,
            Err(e) => return server_error(state, path, &e),
        }
    }
}

/// The bytes of `file`, or `None` when the blob store no longer holds them. A `HEAD` or a
/// `304` sends no body, so for those only the bytes' presence is checked (an empty body).
async fn read(
    state: &AppState,
    method: &Method,
    not_modified: bool,
    file: &SiteFileEntry,
) -> Result<Option<Vec<u8>>, CoreError> {
    let key = BlobKey(file.blob_key.clone());
    if not_modified || *method == Method::HEAD {
        return Ok(state.blobs.exists(&key).await?.then(Vec::new));
    }
    match state.blobs.get(&key).await {
        Ok(bytes) => Ok(Some(bytes)),
        Err(CoreError::NotFound { .. }) => Ok(None),
        Err(e) => Err(e),
    }
}

fn server_error(state: &AppState, path: &str, e: &CoreError) -> Response {
    tracing::error!(%path, error = %e, "site file serve failed");
    crate::error_pages::page_server_error(state)
}

/// The response for `file`, whose bytes are `bytes` (empty for a `HEAD` or a `304`).
fn respond(
    method: &Method,
    not_modified: bool,
    file: &SiteFileEntry,
    etag: &str,
    bytes: Vec<u8>,
) -> Response {
    let mut response = if not_modified {
        StatusCode::NOT_MODIFIED.into_response()
    } else {
        let mut response = Response::new(Body::from(bytes));
        let out = response.headers_mut();
        out.insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static(file.content_type),
        );
        // A HEAD reads no bytes: its length comes from the row.
        if *method == Method::HEAD {
            out.insert(header::CONTENT_LENGTH, HeaderValue::from(file.byte_size));
        }
        response
    };
    let out = response.headers_mut();
    out.insert(
        header::ETAG,
        HeaderValue::from_str(etag).expect("an ETag is quoted hex"),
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
