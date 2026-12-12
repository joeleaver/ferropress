//! The media library: upload, a page of the library, one item's details and uses,
//! the alt-text edit, and delete. Mirrors `ferropress-http/src/admin/media.rs` and
//! `media_library.rs`.

use serde::{Deserialize, Serialize};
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

/// How one place uses a media item (`MediaUse.kind`).
#[derive(Clone, Copy, PartialEq, Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UseKind {
    Featured,
    Inline,
    /// A plugin's custom block in the body names it (`fp_media`).
    Block,
    /// The post's or page's social image (`seo.og_image_media_id`).
    SocialImage,
    Avatar,
    Setting,
    Widget,
}

/// One place that uses a media item. `hidden` marks another author's post or page,
/// whose id and title the server withholds.
#[derive(Clone, PartialEq, Debug, Deserialize)]
pub struct MediaUse {
    pub kind: UseKind,
    pub entity: String,
    #[serde(default)]
    pub id: Option<u64>,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub hidden: bool,
}

/// `GET /admin/api/media/{id}` — the summary fields, the uploader's name, and every
/// place the item is used.
#[derive(Clone, PartialEq, Default, Deserialize)]
pub struct MediaDetail {
    #[serde(flatten)]
    pub summary: MediaSummary,
    #[serde(default)]
    pub uploaded_by: Option<String>,
    #[serde(default)]
    pub usage: Vec<MediaUse>,
    /// The old URL paths that redirect (301) to this item, sorted.
    #[serde(default)]
    pub aliases: Vec<String>,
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

/// `GET /admin/api/media/{id}`.
pub async fn get_media(id: u64) -> Result<MediaDetail, ApiError> {
    let req = Request::get(&format!("/admin/api/media/{id}"))
        .credentials(RequestCredentials::SameOrigin)
        .build()
        .map_err(|e| ApiError::Message(e.to_string()))?;
    read(send(req).await?).await
}

#[derive(Serialize)]
struct UpdateMediaBody<'a> {
    alt: &'a str,
}

/// `PUT /admin/api/media/{id}` — set the alt text; returns the fresh detail.
pub async fn update_media_alt(id: u64, alt: &str) -> Result<MediaDetail, ApiError> {
    let req = Request::put(&format!("/admin/api/media/{id}"))
        .credentials(RequestCredentials::SameOrigin)
        .json(&UpdateMediaBody { alt })
        .map_err(|e| ApiError::Message(e.to_string()))?;
    read(send(req).await?).await
}

#[derive(Serialize)]
struct SetAliasesBody<'a> {
    aliases: &'a [String],
}

/// `PUT /admin/api/media/{id}/aliases` — replace the item's old URL paths (an empty
/// list removes them all); returns the fresh detail.
pub async fn set_media_aliases(id: u64, aliases: &[String]) -> Result<MediaDetail, ApiError> {
    let req = Request::put(&format!("/admin/api/media/{id}/aliases"))
        .credentials(RequestCredentials::SameOrigin)
        .json(&SetAliasesBody { aliases })
        .map_err(|e| ApiError::Message(e.to_string()))?;
    read(send(req).await?).await
}

/// `DELETE /admin/api/media/{id}`. A 409 (still in use) comes back as the server's
/// message naming each use.
pub async fn delete_media(id: u64) -> Result<(), ApiError> {
    let req = Request::delete(&format!("/admin/api/media/{id}"))
        .credentials(RequestCredentials::SameOrigin)
        .build()
        .map_err(|e| ApiError::Message(e.to_string()))?;
    send(req).await.map(|_| ())
}

/// Whether this site serves the media original `token` names: a `HEAD` of its
/// public `/media/{token}` URL (200: it does; 404: no such media here), past the
/// browser's cache, whose year-long copy of a since-deleted original would still
/// answer 200. A value that isn't a media token names nothing.
pub async fn media_exists(token: &str) -> Result<bool, ApiError> {
    if !ferropress_core::is_media_token(token) {
        return Ok(false);
    }
    let req = gloo_net::http::RequestBuilder::new(&ferropress_core::media_url(token))
        .method(gloo_net::http::Method::HEAD)
        .cache(web_sys::RequestCache::NoStore)
        .credentials(RequestCredentials::SameOrigin)
        .build()
        .map_err(|e| ApiError::Message(e.to_string()))?;
    let resp = req
        .send()
        .await
        .map_err(|_| ApiError::Message(NETWORK_ERROR.to_owned()))?;
    match resp.status() {
        200..=299 => Ok(true),
        404 => Ok(false),
        _ => Err(classify(resp).await),
    }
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

    #[test]
    fn detail_reads_the_servers_flattened_shape() {
        let json = r#"{"id":7,"url":"/media/u","filename":"a.png","alt":"x",
            "mime_type":"image/png","width":3,"height":4,"byte_size":99,
            "uploaded_at":5,"uploaded_by":"Ada","aliases":["/old/a.png"],
            "usage":[{"kind":"featured","entity":"post","id":2,"label":"Hi",
                      "status":"draft","hidden":false},
                     {"kind":"inline","entity":"page","id":null,"label":"",
                      "status":"draft","hidden":true}]}"#;
        let d: MediaDetail = serde_json::from_str(json).unwrap();
        assert_eq!(d.summary.id, 7);
        assert_eq!(d.summary.byte_size, 99);
        assert_eq!(d.uploaded_by.as_deref(), Some("Ada"));
        assert_eq!(d.usage[0].kind, UseKind::Featured);
        assert!(d.usage[1].hidden && d.usage[1].id.is_none());
        assert_eq!(d.aliases, ["/old/a.png"]);
    }

    #[test]
    fn use_kinds_read_the_servers_names() {
        for (name, kind) in [
            ("block", UseKind::Block),
            ("social_image", UseKind::SocialImage),
            ("widget", UseKind::Widget),
        ] {
            let read: UseKind = serde_json::from_str(&format!("{name:?}")).unwrap();
            assert_eq!(read, kind);
        }
    }
}
