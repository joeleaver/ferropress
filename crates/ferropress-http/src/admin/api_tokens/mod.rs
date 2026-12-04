//! **API tokens** — per-user bearer credentials for machine clients, managed from the
//! signed-in user's Profile (WordPress's application passwords). An MCP client sends
//! one as `Authorization: Bearer fpat_…` and acts as that user, with that user's role
//! (see [`crate::mcp`]).
//!
//! | Route | Does |
//! |---|---|
//! | `GET /admin/api/profile/tokens` | your tokens: name, hint, created, last used |
//! | `POST /admin/api/profile/tokens` | mint one: `{ "name": "…" }` → the token, with its secret shown once |
//! | `DELETE /admin/api/profile/tokens/{id}` | revoke one of yours (204); anyone else's is 404 |
//!
//! These routes take the session cookie only. A token can't list, mint or revoke
//! tokens: a leaked token must not be able to make itself permanent.
//!
//! The handlers only parse and shape; the rules are in [`service`]. Tokens can also be
//! minted without the admin: `ferropress-server create-token`.

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};

use ferropress_core::api_tokens::ApiTokenRow;

use super::{AdminError, AdminJson, AuthedUser};
use crate::AppState;

pub mod service;

/// One token as its owner sees it. Never carries the secret.
#[derive(Serialize, Debug, Clone, PartialEq, Eq)]
pub struct ApiTokenDto {
    pub id: u64,
    pub name: String,
    /// The token's first characters, to tell tokens apart: `fpat_k3J9xQ…`.
    pub hint: String,
    /// Epoch milliseconds.
    pub created_at: Option<i64>,
    /// Epoch milliseconds, to within a minute; `null` if never used.
    pub last_used_at: Option<i64>,
}

impl From<ApiTokenRow> for ApiTokenDto {
    fn from(row: ApiTokenRow) -> Self {
        ApiTokenDto {
            id: row.id.0,
            name: row.name,
            hint: row.hint,
            created_at: row.created_at,
            last_used_at: row.last_used_at,
        }
    }
}

/// A freshly minted token: its row, and the secret, which is never shown again.
#[derive(Serialize, Debug)]
pub struct CreatedToken {
    pub token: ApiTokenDto,
    pub secret: String,
}

/// `GET /admin/api/profile/tokens` body.
#[derive(Serialize)]
pub struct TokenList {
    pub tokens: Vec<ApiTokenDto>,
}

/// `POST /admin/api/profile/tokens` body.
#[derive(Deserialize)]
pub struct CreateTokenRequest {
    pub name: String,
}

/// `GET /admin/api/profile/tokens` — see [`service::list`].
pub async fn list(
    State(state): State<AppState>,
    who: AuthedUser,
) -> Result<Json<TokenList>, AdminError> {
    let tokens = service::list(&state, &who).await?;
    Ok(Json(TokenList { tokens }))
}

/// `POST /admin/api/profile/tokens` — see [`service::create`]. 201.
pub async fn create(
    State(state): State<AppState>,
    who: AuthedUser,
    AdminJson(body): AdminJson<CreateTokenRequest>,
) -> Result<(StatusCode, Json<CreatedToken>), AdminError> {
    let created = service::create(&state, &who, &body.name).await?;
    Ok((StatusCode::CREATED, Json(created)))
}

/// `DELETE /admin/api/profile/tokens/{id}` — see [`service::revoke`]. 204.
pub async fn revoke(
    State(state): State<AppState>,
    who: AuthedUser,
    Path(id): Path<u64>,
) -> Result<StatusCode, AdminError> {
    service::revoke(&state, &who, id).await?;
    Ok(StatusCode::NO_CONTENT)
}
