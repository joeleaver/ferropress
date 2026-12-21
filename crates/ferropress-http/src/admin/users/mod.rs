//! The admin **Users** API (WordPress's Users screen), Administrator-only
//! (`ManageUsers`): list accounts, create one, change a role / display name /
//! email, set another user's password, and delete an account (see [`delete`] for
//! what happens to its content).
//!
//! Every change takes effect on the target's NEXT request, with no extra
//! bookkeeping: the session extractor re-reads the user each request, so a new
//! role authorizes at once and a deleted user is a 401; a password set here goes
//! through [`set_password_hash`], which revokes every older session.
//!
//! Two guards keep the site administrable: no one changes their own role or
//! deletes their own account here, and the last Administrator can't be demoted or
//! deleted. Writes run under [`AppState::user_lock`] and re-check that the caller
//! is still an Administrator inside it, so two Administrators demoting each other
//! at once can't both succeed.
//!
//! A user changes their OWN password and display name through the profile
//! endpoints ([`super::profile`]), which need the current password for a
//! password change.

mod authored;
pub mod service;

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};

use ferropress_core::role::Role;
use ferropress_core::users::InvalidInput;

use super::{AdminError, AdminJson, AuthedUser};
use crate::AppState;

use service::NewAccount;

/// One account as the Users screen shows it (never the password hash).
#[derive(Serialize)]
pub struct UserRow {
    pub id: u64,
    pub username: String,
    pub display_name: String,
    /// The public name in the account's author archive address, `/author/<author_slug>`
    /// (`ferropress_core::author_slug`): made from the display name when the account was,
    /// and kept. Empty only until start-up gives an older account one.
    pub author_slug: String,
    pub email: String,
    pub role: Role,
    /// Whether the account has a password. One created over MCP has none until an
    /// Administrator sets it, and can't sign in until then.
    pub password_set: bool,
    /// Posts this user is the author of (any status, trash included).
    pub posts: usize,
    /// Pages this user is the author of (any status, trash included).
    pub pages: usize,
}

/// `GET /admin/api/users` body.
#[derive(Serialize)]
pub struct UserList {
    pub users: Vec<UserRow>,
}

/// `POST`/`PUT` response body: the account as it now stands.
#[derive(Serialize)]
pub struct UserResponse {
    pub user: UserRow,
}

/// `POST /admin/api/users` body.
#[derive(Deserialize)]
pub struct CreateUser {
    pub username: String,
    /// Defaults to the username.
    #[serde(default)]
    pub display_name: Option<String>,
    pub email: String,
    pub role: String,
    pub password: String,
}

/// `PUT /admin/api/users/{id}` body: each field present is changed.
#[derive(Deserialize, Default)]
pub struct UpdateUser {
    #[serde(default)]
    pub role: Option<String>,
    #[serde(default)]
    pub display_name: Option<String>,
    #[serde(default)]
    pub email: Option<String>,
}

/// `PUT /admin/api/users/{id}/password` body.
#[derive(Deserialize)]
pub struct SetPassword {
    pub password: String,
}

impl From<InvalidInput> for AdminError {
    fn from(err: InvalidInput) -> Self {
        AdminError::BadRequest(err.message).on_field(err.field)
    }
}

/// `DELETE /admin/api/users/{id}` query.
#[derive(Deserialize)]
pub struct DeleteQuery {
    /// The user to give the deleted user's posts and pages to.
    #[serde(default)]
    pub reassign_to: Option<u64>,
}

/// `GET /admin/api/users` — every account, by username.
pub async fn list(
    State(state): State<AppState>,
    who: AuthedUser,
) -> Result<Json<UserList>, AdminError> {
    service::list(&state, &who).await.map(Json)
}

/// `POST /admin/api/users` — create an account (201). A taken username or email
/// is a 409 naming the field; any invalid input is a 400 naming it.
pub async fn create(
    State(state): State<AppState>,
    who: AuthedUser,
    AdminJson(body): AdminJson<CreateUser>,
) -> Result<(StatusCode, Json<UserResponse>), AdminError> {
    let user = service::create(
        &state,
        &who,
        NewAccount {
            username: &body.username,
            display_name: body.display_name.as_deref(),
            email: &body.email,
            role: &body.role,
            password: Some(&body.password),
        },
    )
    .await?;
    Ok((StatusCode::CREATED, Json(UserResponse { user })))
}

/// `PUT /admin/api/users/{id}` — change a role, display name or email.
pub async fn update(
    State(state): State<AppState>,
    who: AuthedUser,
    Path(id): Path<u64>,
    AdminJson(body): AdminJson<UpdateUser>,
) -> Result<Json<UserResponse>, AdminError> {
    let user = service::update(&state, &who, id, &body).await?;
    Ok(Json(UserResponse { user }))
}

/// `PUT /admin/api/users/{id}/password` — set another user's password (204). It
/// signs them out everywhere; refused for the caller's own account.
pub async fn set_password(
    State(state): State<AppState>,
    who: AuthedUser,
    Path(id): Path<u64>,
    AdminJson(body): AdminJson<SetPassword>,
) -> Result<StatusCode, AdminError> {
    service::set_password(&state, &who, id, &body.password).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// `DELETE /admin/api/users/{id}[?reassign_to=N]` — delete an account (204); see
/// [`authored::delete`] for the rules.
pub async fn delete(
    State(state): State<AppState>,
    who: AuthedUser,
    Path(id): Path<u64>,
    Query(query): Query<DeleteQuery>,
) -> Result<StatusCode, AdminError> {
    service::delete(&state, &who, id, query.reassign_to).await?;
    Ok(StatusCode::NO_CONTENT)
}
