//! The active theme's block styles (`GET /admin/api/block-styles`), for the Style menu
//! on the editor's layout, cell, image, gallery and button cards.

use serde::Deserialize;
use web_sys::RequestCredentials;

use gloo_net::http::Request;

use super::{ApiError, NETWORK_ERROR, classify};

/// One style the active theme declares: its name (what a block stores), the label the
/// menu shows, and the block kinds it is for.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct BlockStyleOption {
    pub name: String,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub blocks: Vec<String>,
}

/// `GET /admin/api/block-styles` — the active theme's block styles. Any editing role
/// may read them (theme metadata, not content). A 401 routes back to login.
pub async fn list_block_styles() -> Result<Vec<BlockStyleOption>, ApiError> {
    let resp = Request::get("/admin/api/block-styles")
        .credentials(RequestCredentials::SameOrigin)
        .send()
        .await
        .map_err(|_| ApiError::Message(NETWORK_ERROR.to_owned()))?;
    if !resp.ok() {
        return Err(classify(resp).await);
    }
    resp.json::<Vec<BlockStyleOption>>()
        .await
        .map_err(|e| ApiError::Message(e.to_string()))
}
