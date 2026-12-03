//! Comment moderation.
//!
//! The DTOs mirror `ferropress-http/src/admin/comments/`. A moderation action answers
//! the comment's row as it now stands; the screen refetches its page and counts after
//! each one, since an action moves the comment out of the status being shown.

use gloo_net::http::Request;
use serde::Deserialize;
use web_sys::RequestCredentials;

use super::{ApiError, NETWORK_ERROR, classify};

/// The moderation statuses, in the order the screen's tabs show them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum CommentStatus {
    #[default]
    Pending,
    Approved,
    Spam,
    Trash,
}

impl CommentStatus {
    pub const ALL: [CommentStatus; 4] = [
        CommentStatus::Pending,
        CommentStatus::Approved,
        CommentStatus::Spam,
        CommentStatus::Trash,
    ];

    /// Parse a wire name; `None` for anything else.
    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|status| status.as_str() == s)
    }

    /// The wire name (`?status=`).
    pub fn as_str(self) -> &'static str {
        match self {
            CommentStatus::Pending => "pending",
            CommentStatus::Approved => "approved",
            CommentStatus::Spam => "spam",
            CommentStatus::Trash => "trash",
        }
    }
}

/// How many comments are in each status.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Deserialize)]
pub struct CommentCounts {
    #[serde(default)]
    pub pending: usize,
    #[serde(default)]
    pub approved: usize,
    #[serde(default)]
    pub spam: usize,
    #[serde(default)]
    pub trash: usize,
}

impl CommentCounts {
    pub fn of(&self, status: CommentStatus) -> usize {
        match status {
            CommentStatus::Pending => self.pending,
            CommentStatus::Approved => self.approved,
            CommentStatus::Spam => self.spam,
            CommentStatus::Trash => self.trash,
        }
    }
}

/// The post or page a comment was left on.
#[derive(Clone, Debug, PartialEq, Default, Deserialize)]
pub struct CommentTarget {
    #[serde(default)]
    pub kind: String,
    pub id: u64,
    #[serde(default)]
    pub title: String,
    /// The public permalink; absent while the target is unpublished.
    #[serde(default)]
    pub url: Option<String>,
}

/// One comment.
#[derive(Clone, Debug, PartialEq, Default, Deserialize)]
pub struct CommentRow {
    pub id: u64,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub author_name: String,
    #[serde(default)]
    pub author_email: Option<String>,
    #[serde(default)]
    pub author_url: Option<String>,
    #[serde(default)]
    pub body: String,
    /// RFC3339 UTC.
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub parent_id: Option<u64>,
    #[serde(default)]
    pub on: Option<CommentTarget>,
}

/// `GET /admin/api/comments` — one page of a status.
#[derive(Clone, Debug, PartialEq, Default, Deserialize)]
pub struct CommentPage {
    #[serde(default)]
    pub comments: Vec<CommentRow>,
    #[serde(default)]
    pub total: usize,
    #[serde(default)]
    pub page: usize,
    #[serde(default)]
    pub per_page: usize,
    #[serde(default)]
    pub counts: CommentCounts,
}

/// One moderation action (`POST /admin/api/comments/{id}/{action}`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommentAction {
    Approve,
    Unapprove,
    Spam,
    Trash,
    Restore,
}

impl CommentAction {
    pub fn as_str(self) -> &'static str {
        match self {
            CommentAction::Approve => "approve",
            CommentAction::Unapprove => "unapprove",
            CommentAction::Spam => "spam",
            CommentAction::Trash => "trash",
            CommentAction::Restore => "restore",
        }
    }
}

/// `GET /admin/api/comments?status=…&page=…&per_page=…`.
pub async fn list_comments(
    status: CommentStatus,
    page: usize,
    per_page: usize,
) -> Result<CommentPage, ApiError> {
    let uri = format!(
        "/admin/api/comments?status={}&page={page}&per_page={per_page}",
        status.as_str()
    );
    read_json(Request::get(&uri).credentials(RequestCredentials::SameOrigin)).await
}

/// `GET /admin/api/comments/counts`.
pub async fn comment_counts() -> Result<CommentCounts, ApiError> {
    read_json(
        Request::get("/admin/api/comments/counts").credentials(RequestCredentials::SameOrigin),
    )
    .await
}

/// `POST /admin/api/comments/{id}/{action}`.
pub async fn moderate_comment(id: u64, action: CommentAction) -> Result<CommentRow, ApiError> {
    let uri = format!("/admin/api/comments/{id}/{}", action.as_str());
    read_json(Request::post(&uri).credentials(RequestCredentials::SameOrigin)).await
}

/// `DELETE /admin/api/comments/{id}` — only a trashed comment; gone for good.
pub async fn delete_comment(id: u64) -> Result<(), ApiError> {
    let resp = Request::delete(&format!("/admin/api/comments/{id}"))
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
