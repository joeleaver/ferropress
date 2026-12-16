//! `GET /admin/api/block-styles`: the block styles the active theme declares (its
//! `[block_styles]`), for the editor's Style menu. MCP's `list_block_styles` calls the same
//! [`list`]. Any editing role may read them: they are theme metadata, not content.

use axum::Json;
use axum::extract::State;
use ferropress_core::role::Capability;
use ferropress_serve::block_styles::BlockStyleOption;

use super::{AdminError, AuthedUser};
use crate::AppState;

/// The active theme's block styles (`name`, `label`, `blocks`), in name order.
pub fn list(state: &AppState, who: &AuthedUser) -> Result<Vec<BlockStyleOption>, AdminError> {
    who.require(Capability::EditOwnContent)?;
    Ok(state.theme.block_styles())
}

/// `GET /admin/api/block-styles`.
pub async fn get(
    State(state): State<AppState>,
    who: AuthedUser,
) -> Result<Json<Vec<BlockStyleOption>>, AdminError> {
    list(&state, &who).map(Json)
}
