//! Site files (Administrator-only): files served as uploaded at a path of their own.
//! Mirrors `ferropress-http/src/admin/site_files/`.
//!
//! The upload returns a [`SaveError`], so a refusal names the field it is about (`path`,
//! `file`, `replace`) and the form can mark it.

use serde::Deserialize;
use web_sys::{FormData, RequestCredentials};

use gloo_net::http::Request;

use super::{ApiError, NETWORK_ERROR, SaveError, classify, classify_save, send_empty};

/// One site file (`GET /admin/api/site-files` row).
#[derive(Clone, PartialEq, Debug, Default, Deserialize)]
pub struct SiteFileRow {
    pub id: u64,
    /// The path it is served at, which is also its address on the site (`/tool.html`).
    #[serde(default)]
    pub path: String,
    /// The `Content-Type` it is served with (from its extension).
    #[serde(default)]
    pub content_type: String,
    #[serde(default)]
    pub byte_size: u64,
    /// When it was first uploaded (ms since the epoch).
    #[serde(default)]
    pub created_at: Option<i64>,
    /// When its bytes were last written (ms since the epoch).
    #[serde(default)]
    pub updated_at: Option<i64>,
}

#[derive(Deserialize)]
struct SiteFileList {
    files: Vec<SiteFileRow>,
}

/// `GET /admin/api/site-files`: every site file, by path.
pub async fn list_site_files() -> Result<Vec<SiteFileRow>, ApiError> {
    let resp = Request::get("/admin/api/site-files")
        .credentials(RequestCredentials::SameOrigin)
        .send()
        .await
        .map_err(|_| ApiError::Message(NETWORK_ERROR.to_owned()))?;
    if !resp.ok() {
        return Err(classify(resp).await);
    }
    resp.json::<SiteFileList>()
        .await
        .map(|l| l.files)
        .map_err(|e| ApiError::Message(e.to_string()))
}

/// `POST /admin/api/site-files`: upload `file` to `path`, overwriting a file already
/// there only when `replace`. The browser sets the multipart boundary from the
/// `FormData` body, so no content-type header is set here.
pub async fn upload_site_file(
    file: &web_sys::File,
    path: &str,
    replace: bool,
) -> Result<SiteFileRow, SaveError> {
    let form = FormData::new()
        .map_err(|_| SaveError::unattributed("your browser blocked the upload form"))?;
    form.append_with_blob_and_filename("file", file, &file.name())
        .map_err(|_| SaveError::unattributed("your browser couldn\u{2019}t attach the file"))?;
    let _ = form.append_with_str("path", path);
    let _ = form.append_with_str("replace", if replace { "true" } else { "false" });
    let req = Request::post("/admin/api/site-files")
        .credentials(RequestCredentials::SameOrigin)
        .body(form)
        .map_err(|e| SaveError::unattributed(e.to_string()))?;
    let resp = req
        .send()
        .await
        .map_err(|_| SaveError::unattributed(NETWORK_ERROR))?;
    if !resp.ok() {
        return Err(classify_save(resp).await);
    }
    resp.json::<SiteFileRow>()
        .await
        .map_err(|e| SaveError::unattributed(e.to_string()))
}

/// `DELETE /admin/api/site-files/{id}`.
pub async fn delete_site_file(id: u64) -> Result<(), SaveError> {
    send_empty::<()>(
        Request::delete(&format!("/admin/api/site-files/{id}")),
        None,
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The list as the server writes it (`admin/site_files::list`).
    #[test]
    fn reads_the_servers_site_files() {
        let json = r#"{"files":[{"id":4,"path":"/tool.html",
            "content_type":"text/html; charset=utf-8","byte_size":14537,
            "sha256":"ab12","created_at":1765800000000,"updated_at":1765810000000}]}"#;
        let list: SiteFileList = serde_json::from_str(json).unwrap();
        assert_eq!(list.files.len(), 1);
        let f = &list.files[0];
        assert_eq!((f.id, f.path.as_str()), (4, "/tool.html"));
        assert_eq!(f.byte_size, 14537);
        assert_eq!(f.updated_at, Some(1765810000000));
    }
}
