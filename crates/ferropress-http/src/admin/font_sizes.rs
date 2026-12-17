//! `GET /admin/api/font-sizes`: the font sizes the active theme declares (its
//! `[[font_sizes]]`), for the editor's Size menu. MCP's `list_font_sizes` calls the same
//! [`list`]. Any editing role may read them: they are theme metadata, not content.

use axum::Json;
use axum::extract::State;
use ferropress_core::role::Capability;
use ferropress_serve::font_sizes::FontSizeOption;

use super::{AdminError, AuthedUser};
use crate::AppState;

/// The active theme's font sizes (`name`, `label`), in the order it declares them.
pub fn list(state: &AppState, who: &AuthedUser) -> Result<Vec<FontSizeOption>, AdminError> {
    who.require(Capability::EditOwnContent)?;
    Ok(state.theme.font_sizes())
}

/// `GET /admin/api/font-sizes`.
pub async fn get(
    State(state): State<AppState>,
    who: AuthedUser,
) -> Result<Json<Vec<FontSizeOption>>, AdminError> {
    list(&state, &who).map(Json)
}
