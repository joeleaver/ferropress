//! `GET /admin/api/colors`: the text colours the active theme declares (its
//! `[[colors]]`), for the editor's colour menu. MCP's `list_colors` calls the same
//! [`list`]. Any editing role may read them: they are theme metadata, not content.

use axum::Json;
use axum::extract::State;
use ferropress_core::role::Capability;
use ferropress_serve::colors::ColorOption;

use super::{AdminError, AuthedUser};
use crate::AppState;

/// The active theme's colours (`name`, `label`, `swatch`), in the order it declares them.
pub fn list(state: &AppState, who: &AuthedUser) -> Result<Vec<ColorOption>, AdminError> {
    who.require(Capability::EditOwnContent)?;
    Ok(state.theme.colors())
}

/// `GET /admin/api/colors`.
pub async fn get(
    State(state): State<AppState>,
    who: AuthedUser,
) -> Result<Json<Vec<ColorOption>>, AdminError> {
    list(&state, &who).map(Json)
}
