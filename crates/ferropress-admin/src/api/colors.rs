//! The active theme's text colours (`GET /admin/api/colors`), for the toolbar's colour
//! menu.

use serde::Deserialize;
use web_sys::RequestCredentials;

use gloo_net::http::Request;

use super::{ApiError, NETWORK_ERROR, classify};

/// One colour the active theme declares: its name (what a run of text stores), the label
/// the menu shows, and its swatch (`#rrggbb`, how the editor draws it).
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct ColorOption {
    pub name: String,
    #[serde(default)]
    pub label: String,
    pub swatch: String,
}

/// `GET /admin/api/colors` — the active theme's colours, in its order. Any editing role
/// may read them (theme metadata, not content). A 401 routes back to login.
pub async fn list_colors() -> Result<Vec<ColorOption>, ApiError> {
    let resp = Request::get("/admin/api/colors")
        .credentials(RequestCredentials::SameOrigin)
        .send()
        .await
        .map_err(|_| ApiError::Message(NETWORK_ERROR.to_owned()))?;
    if !resp.ok() {
        return Err(classify(resp).await);
    }
    resp.json::<Vec<ColorOption>>()
        .await
        .map_err(|e| ApiError::Message(e.to_string()))
}
