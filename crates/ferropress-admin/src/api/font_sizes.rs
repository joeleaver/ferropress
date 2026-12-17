//! The active theme's font sizes (`GET /admin/api/font-sizes`), for the toolbar's Size
//! menu.

use serde::Deserialize;
use web_sys::RequestCredentials;

use gloo_net::http::Request;

use super::{ApiError, NETWORK_ERROR, classify};

/// One size the active theme declares: its name (what a paragraph or heading stores) and
/// the label the menu shows.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct FontSizeOption {
    pub name: String,
    #[serde(default)]
    pub label: String,
}

/// `GET /admin/api/font-sizes` — the active theme's font sizes, in its order. Any editing
/// role may read them (theme metadata, not content). A 401 routes back to login.
pub async fn list_font_sizes() -> Result<Vec<FontSizeOption>, ApiError> {
    let resp = Request::get("/admin/api/font-sizes")
        .credentials(RequestCredentials::SameOrigin)
        .send()
        .await
        .map_err(|_| ApiError::Message(NETWORK_ERROR.to_owned()))?;
    if !resp.ok() {
        return Err(classify(resp).await);
    }
    resp.json::<Vec<FontSizeOption>>()
        .await
        .map_err(|e| ApiError::Message(e.to_string()))
}
