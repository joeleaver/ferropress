//! The media library: upload and a page of the library. Mirrors `ferropress-http/src/admin/media.rs` and
//! `media_library.rs`.

use serde::Deserialize;
use web_sys::{FormData, RequestCredentials};

use gloo_net::http::{Request, Response};

use super::{ApiError, NETWORK_ERROR, classify, encode_query};

/// `POST /admin/api/media` response. `url` (`/media/{uuid}`) is what the editor
/// inserts as the image `src`; `id` is the Media's handle, echoed back as
/// `featured_media` to set the relation. (The server also returns dimensions +
/// mime; serde ignores the fields we don't use.)
#[derive(Deserialize)]
pub struct UploadResponse {
    #[serde(default)]
    pub id: u64,
    #[serde(default)]
    pub url: String,
}

/// `POST /admin/api/media` — upload an image as multipart (`file` + `alt`). The
/// browser sets the `multipart/form-data` boundary from the `FormData` body, so we
/// must NOT set a content-type header. Returns the new media's id + served URL; a 401
/// routes back to login.
pub async fn upload_media(form: FormData) -> Result<UploadResponse, ApiError> {
    let req = Request::post("/admin/api/media")
        .credentials(RequestCredentials::SameOrigin)
        .body(form)
        .map_err(|e| ApiError::Message(e.to_string()))?;
    let resp = send(req).await?;
    read(resp).await
}

/// One row of the media library. `url` (`/media/{uuid}`) is the thumbnail src; `id`
/// is the Media handle a picker writes back (a `MediaPicker` value, a featured
/// image). (`Default` exists only to satisfy the rinch `#[component]` macro, whose
/// props must default.)
#[derive(Clone, PartialEq, Default, Deserialize)]
pub struct MediaSummary {
    pub id: u64,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub filename: String,
    #[serde(default)]
    pub alt: String,
    #[serde(default)]
    pub mime_type: String,
    #[serde(default)]
    pub width: u32,
    #[serde(default)]
    pub height: u32,
    #[serde(default)]
    pub byte_size: u64,
    #[serde(default)]
    pub uploaded_at: Option<i64>,
}

/// `GET /admin/api/media` — one page of the library, newest first, and how many
/// items match in all.
#[derive(Clone, PartialEq, Default, Deserialize)]
pub struct MediaPage {
    pub items: Vec<MediaSummary>,
    pub total: usize,
    pub page: usize,
    pub per_page: usize,
}

impl MediaPage {
    /// How many pages the filter spans (at least 1, so "page 1 of 1" reads right
    /// for an empty library).
    pub fn page_count(&self) -> usize {
        if self.per_page == 0 {
            return 1;
        }
        self.total.div_ceil(self.per_page).max(1)
    }
}

/// `GET /admin/api/media?page=&per_page=&q=` — `page` is 1-based; an empty `q`
/// lists everything.
pub async fn list_media(page: usize, per_page: usize, q: &str) -> Result<MediaPage, ApiError> {
    let mut url = format!("/admin/api/media?page={page}&per_page={per_page}");
    if !q.trim().is_empty() {
        url.push_str("&q=");
        url.push_str(&encode_query(q.trim()));
    }
    let req = Request::get(&url).credentials(RequestCredentials::SameOrigin);
    read(send(req.build().map_err(|e| ApiError::Message(e.to_string()))?).await?).await
}

/// Send `req`; a non-2xx becomes an [`ApiError`] (401 → `Unauthorized`).
async fn send(req: gloo_net::http::Request) -> Result<Response, ApiError> {
    let resp = req
        .send()
        .await
        .map_err(|_| ApiError::Message(NETWORK_ERROR.to_owned()))?;
    if !resp.ok() {
        return Err(classify(resp).await);
    }
    Ok(resp)
}

/// Decode a successful response's JSON body.
async fn read<T: serde::de::DeserializeOwned>(resp: Response) -> Result<T, ApiError> {
    resp.json::<T>()
        .await
        .map_err(|e| ApiError::Message(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_count_rounds_up_and_is_never_zero() {
        let page = |total, per_page| MediaPage {
            total,
            per_page,
            ..MediaPage::default()
        };
        assert_eq!(page(0, 40).page_count(), 1);
        assert_eq!(page(40, 40).page_count(), 1);
        assert_eq!(page(41, 40).page_count(), 2);
        assert_eq!(page(5, 2).page_count(), 3);
    }
}
