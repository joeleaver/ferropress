//! Island ↔ server wire types and the `gloo-net` fetch helpers.
//!
//! The DTOs mirror the JSON the island API emits/accepts in
//! `ferropress-http/src/island/` — they are the SOURCE-OF-TRUTH-by-mirroring on
//! the client side. serde ignores unknown fields, so the client deliberately
//! reads only the subset it renders; a future shared `ferropress-island-api`
//! types crate would remove the mirroring (deferred). Every fetch error collapses
//! to a `String` because the islands only ever surface a generic state to the
//! user — the real cause goes to the browser console via the panic hook / logs.

use serde::{Deserialize, Serialize};

/// A public comment as listed by `GET /api/comments` (PII fields are never sent).
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct CommentDto {
    pub id: u64,
    #[serde(default)]
    pub author_name: String,
    #[serde(default)]
    pub author_url: Option<String>,
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub parent_id: Option<u64>,
}

/// One hit from `GET /api/search`.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct SearchHit {
    pub id: u64,
    /// The post's permalink, percent-encoded by the server: the result links here.
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub excerpt: String,
}

/// The `POST /api/comments` body. Omitting `author_email` when blank lets the
/// server treat it as absent (it stores email only when present).
#[derive(Serialize)]
pub struct NewComment<'a> {
    pub slug: &'a str,
    pub author_name: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub author_email: Option<&'a str>,
    pub body: &'a str,
}

/// The path of the current page, as its URL carries it (percent-encoded by the browser:
/// `caf%C3%A9`), slashes trimmed: a flat post slug like `hello`, or a nested page path like
/// `about/team`. The comments API decodes it exactly as it decoded the page request, so it
/// names the page that was served. Empty when at the site root.
pub fn current_slug() -> String {
    web_sys::window()
        .and_then(|w| w.location().pathname().ok())
        .map(|p| p.trim_matches('/').to_owned())
        .unwrap_or_default()
}

/// `GET /api/comments?slug=…` → the approved comments for `slug`.
pub async fn fetch_comments(slug: &str) -> Result<Vec<CommentDto>, String> {
    let resp = gloo_net::http::Request::get("/api/comments")
        .query([("slug", slug)])
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if !resp.ok() {
        return Err(format!("comments request failed: {}", resp.status()));
    }
    resp.json::<Vec<CommentDto>>()
        .await
        .map_err(|e| e.to_string())
}

/// `POST /api/comments` — submit a new (pending) comment.
pub async fn post_comment(body: &NewComment<'_>) -> Result<(), String> {
    let resp = gloo_net::http::Request::post("/api/comments")
        .json(body)
        .map_err(|e| e.to_string())?
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if !resp.ok() {
        return Err(format!("comment submit failed: {}", resp.status()));
    }
    Ok(())
}

/// `GET /api/search?q=…` → matching published posts, best-ranked first.
pub async fn fetch_search(query: &str) -> Result<Vec<SearchHit>, String> {
    let resp = gloo_net::http::Request::get("/api/search")
        .query([("q", query)])
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if !resp.ok() {
        return Err(format!("search request failed: {}", resp.status()));
    }
    resp.json::<Vec<SearchHit>>()
        .await
        .map_err(|e| e.to_string())
}

/// A display date from an RFC3339 timestamp: just the `YYYY-MM-DD` date part
/// (no date library in the wasm bundle for v1; relative time is a refinement).
pub fn fmt_date(created_at: &str) -> String {
    created_at
        .split('T')
        .next()
        .unwrap_or(created_at)
        .to_owned()
}
