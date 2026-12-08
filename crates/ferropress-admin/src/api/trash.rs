//! The trash for posts and pages: list what is in it, move an entry there, bring
//! one back (as a draft), and delete one for good. Mirrors
//! `ferropress-http/src/admin/trash.rs`; the same routes exist for both kinds, under
//! `/admin/api/posts` and `/admin/api/pages`.

use gloo_net::http::Request;
use serde::Deserialize;
use web_sys::RequestCredentials;

use super::{ApiError, NETWORK_ERROR, PageSummary, PostSummary, classify};

/// Which collection an entry is in: its route segment.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Collection {
    Posts,
    Pages,
}

impl Collection {
    fn segment(self) -> &'static str {
        match self {
            Collection::Posts => "posts",
            Collection::Pages => "pages",
        }
    }
}

/// What trashing or restoring answers: the entry's new status, and when it was
/// trashed (`None` once restored).
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct TrashState {
    pub id: u64,
    pub status: String,
    #[serde(default)]
    pub trashed_at: Option<i64>,
}

/// `GET /admin/api/posts/trash` — the trashed posts you can edit, newest first.
pub async fn list_trashed_posts() -> Result<Vec<PostSummary>, ApiError> {
    read_json(Request::get("/admin/api/posts/trash")).await
}

/// `GET /admin/api/pages/trash` — the trashed pages you can edit, newest first.
pub async fn list_trashed_pages() -> Result<Vec<PageSummary>, ApiError> {
    read_json(Request::get("/admin/api/pages/trash")).await
}

/// `POST /admin/api/{posts|pages}/{id}/trash` — take it off the site, into the trash.
pub async fn trash_entry(of: Collection, id: u64) -> Result<TrashState, ApiError> {
    let uri = format!("/admin/api/{}/{id}/trash", of.segment());
    read_json(Request::post(&uri)).await
}

/// `POST /admin/api/{posts|pages}/{id}/restore` — out of the trash, as a draft.
pub async fn restore_entry(of: Collection, id: u64) -> Result<TrashState, ApiError> {
    let uri = format!("/admin/api/{}/{id}/restore", of.segment());
    read_json(Request::post(&uri)).await
}

/// `DELETE /admin/api/{posts|pages}/{id}` — delete a trashed entry for good.
pub async fn delete_entry(of: Collection, id: u64) -> Result<(), ApiError> {
    let uri = format!("/admin/api/{}/{id}", of.segment());
    let resp = Request::delete(&uri)
        .credentials(RequestCredentials::SameOrigin)
        .send()
        .await
        .map_err(|_| ApiError::Message(NETWORK_ERROR.to_owned()))?;
    if !resp.ok() {
        return Err(classify(resp).await);
    }
    Ok(())
}

async fn read_json<T: serde::de::DeserializeOwned>(
    req: gloo_net::http::RequestBuilder,
) -> Result<T, ApiError> {
    let resp = req
        .credentials(RequestCredentials::SameOrigin)
        .send()
        .await
        .map_err(|_| ApiError::Message(NETWORK_ERROR.to_owned()))?;
    if !resp.ok() {
        return Err(classify(resp).await);
    }
    resp.json::<T>()
        .await
        .map_err(|e| ApiError::Message(e.to_string()))
}
