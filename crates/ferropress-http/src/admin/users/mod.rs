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

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use tokio::sync::MutexGuard;

use ferropress_auth::hash_password;
use ferropress_core::USER_TYPE;
use ferropress_core::error::CoreError;
use ferropress_core::role::{Capability, Role};
use ferropress_core::session::set_password_hash;
use ferropress_core::users::{self, InvalidInput, NewUser};
use ferropress_core::value::{FieldMap, Object, ObjectId, TypeName, Value};

use super::session::role_of;
use super::{AdminError, AdminJson, AuthedUser};
use crate::AppState;
use crate::fields::str_field;

pub use authored::{DeleteQuery, delete};

/// One account as the Users screen shows it (never the password hash).
#[derive(Serialize)]
pub struct UserRow {
    pub id: u64,
    pub username: String,
    pub display_name: String,
    pub email: String,
    pub role: Role,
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
#[derive(Deserialize)]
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

/// `GET /admin/api/users` — every account, by username.
pub async fn list(
    State(state): State<AppState>,
    who: AuthedUser,
) -> Result<Json<UserList>, AdminError> {
    who.require(Capability::ManageUsers)?;
    let rows = state.store.scan(&TypeName::from(USER_TYPE)).await?;
    let counts = authored::count_all(&state).await?;
    let mut users = rows
        .iter()
        .map(|row| {
            let (posts, pages) = counts.get(&row.id).copied().unwrap_or((0, 0));
            user_row(row, posts, pages)
        })
        .collect::<Result<Vec<_>, _>>()?;
    users.sort_by(|a, b| a.username.cmp(&b.username));
    Ok(Json(UserList { users }))
}

/// `POST /admin/api/users` — create an account (201). A taken username or email
/// is a 409 naming the field; any invalid input is a 400 naming it.
pub async fn create(
    State(state): State<AppState>,
    who: AuthedUser,
    AdminJson(body): AdminJson<CreateUser>,
) -> Result<(StatusCode, Json<UserResponse>), AdminError> {
    who.require(Capability::ManageUsers)?;
    let username = users::validate_username(&body.username)?;
    let display_name =
        users::validate_display_name(body.display_name.as_deref().unwrap_or(&username))?;
    let email = users::validate_email(&body.email)?;
    let role = users::parse_role(&body.role)?;
    users::validate_password(&body.password)?;
    // Argon2 is deliberately slow: hash before taking the lock.
    let password_hash = hash_password(&body.password)
        .map_err(|e| AdminError::Internal(CoreError::Store(format!("hashing password: {e}"))))?;

    let _guard = lock_as_admin(&state, &who).await?;
    ensure_free(&state, "slug", &username, None)
        .await
        .map_err(|e| e.on_field("username"))?;
    ensure_free(&state, "email", &email, None)
        .await
        .map_err(|e| e.on_field("email"))?;
    let fields = users::new_user_fields(NewUser {
        username,
        display_name,
        email,
        role,
        password_hash,
    });
    let id = state
        .store
        .create(&TypeName::from(USER_TYPE), fields)
        .await
        .map_err(unique_to_conflict)?;
    let row = state.store.get(&TypeName::from(USER_TYPE), id).await?;
    Ok((
        StatusCode::CREATED,
        Json(UserResponse {
            user: user_row(&row, 0, 0)?,
        }),
    ))
}

/// `PUT /admin/api/users/{id}` — change a role, display name or email.
pub async fn update(
    State(state): State<AppState>,
    who: AuthedUser,
    Path(id): Path<u64>,
    AdminJson(body): AdminJson<UpdateUser>,
) -> Result<Json<UserResponse>, AdminError> {
    who.require(Capability::ManageUsers)?;
    let role = body.role.as_deref().map(users::parse_role).transpose()?;
    let display_name = body
        .display_name
        .as_deref()
        .map(users::validate_display_name)
        .transpose()?;
    let email = body
        .email
        .as_deref()
        .map(users::validate_email)
        .transpose()?;

    let _guard = lock_as_admin(&state, &who).await?;
    let id = ObjectId(id);
    let current = state.store.get(&TypeName::from(USER_TYPE), id).await?;
    let mut patch = FieldMap::new();
    if let Some(role) = role {
        let current_role = role_of(&current)?;
        if role != current_role {
            if id == who.id {
                return Err(
                    AdminError::BadRequest("you can't change your own role".to_owned())
                        .on_field("role"),
                );
            }
            ensure_not_last_admin(&state, current_role, "demote")
                .await
                .map_err(|e| e.on_field("role"))?;
            patch.insert("role".to_owned(), Value::String(role.as_str().to_owned()));
        }
    }
    if let Some(name) = display_name {
        let bio = str_field(&current, "bio").unwrap_or_default();
        patch.insert(
            "plaintext".to_owned(),
            Value::String(users::user_plaintext(&name, &bio)),
        );
        patch.insert("display_name".to_owned(), Value::String(name));
    }
    if let Some(email) = email {
        ensure_free(&state, "email", &email, Some(id))
            .await
            .map_err(|e| e.on_field("email"))?;
        patch.insert("email".to_owned(), Value::String(email));
    }
    if !patch.is_empty() {
        state
            .store
            .update(&TypeName::from(USER_TYPE), id, patch)
            .await
            .map_err(unique_to_conflict)?;
    }
    let row = state.store.get(&TypeName::from(USER_TYPE), id).await?;
    let (posts, pages) = authored::count_for(&state, id).await?;
    Ok(Json(UserResponse {
        user: user_row(&row, posts, pages)?,
    }))
}

/// `PUT /admin/api/users/{id}/password` — set another user's password (204). It
/// signs them out everywhere. Your own password is changed from your profile,
/// which asks for the current one, so this refuses `id` = the caller.
pub async fn set_password(
    State(state): State<AppState>,
    who: AuthedUser,
    Path(id): Path<u64>,
    AdminJson(body): AdminJson<SetPassword>,
) -> Result<StatusCode, AdminError> {
    who.require(Capability::ManageUsers)?;
    let id = ObjectId(id);
    if id == who.id {
        return Err(AdminError::BadRequest(
            "change your own password from your profile".to_owned(),
        ));
    }
    users::validate_password(&body.password)?;
    let password_hash = hash_password(&body.password)
        .map_err(|e| AdminError::Internal(CoreError::Store(format!("hashing password: {e}"))))?;

    let _guard = lock_as_admin(&state, &who).await?;
    // 404 for a missing user (set_password_hash would report the same, but
    // checking first keeps a typo'd id from looking like a store fault).
    state.store.get(&TypeName::from(USER_TYPE), id).await?;
    set_password_hash(state.store.as_ref(), id, password_hash).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Take the Users write lock, then re-read the caller: they must still exist and
/// still be an Administrator. The extractor read their role before the lock, and
/// another Administrator may have demoted them since.
async fn lock_as_admin<'a>(
    state: &'a AppState,
    who: &AuthedUser,
) -> Result<MutexGuard<'a, ()>, AdminError> {
    let guard = state.user_lock.lock().await;
    let me = match state.store.get(&TypeName::from(USER_TYPE), who.id).await {
        Ok(me) => me,
        Err(CoreError::NotFound { .. }) => return Err(AdminError::Unauthorized),
        Err(other) => return Err(AdminError::Internal(other)),
    };
    if !role_of(&me)?.has(Capability::ManageUsers) {
        return Err(AdminError::Forbidden);
    }
    Ok(guard)
}

/// Refuse (409) to take the Administrator role away from a user whose role is
/// `role` when they are the only Administrator. `verb` names the action.
async fn ensure_not_last_admin(state: &AppState, role: Role, verb: &str) -> Result<(), AdminError> {
    if role != Role::Administrator {
        return Ok(());
    }
    if users::count_with_role(state.store.as_ref(), Role::Administrator).await? <= 1 {
        return Err(AdminError::Conflict(format!(
            "you can't {verb} the last Administrator"
        )));
    }
    Ok(())
}

/// 409 when another user (not `except`) already has `value` in the unique `field`.
async fn ensure_free(
    state: &AppState,
    field: &str,
    value: &str,
    except: Option<ObjectId>,
) -> Result<(), AdminError> {
    match users::find_user_by(state.store.as_ref(), field, value).await? {
        Some(other) if Some(other.id) != except => {
            let what = if field == "slug" { "username" } else { field };
            Err(AdminError::Conflict(format!(
                "another account already uses that {what}"
            )))
        }
        _ => Ok(()),
    }
}

/// A unique-constraint failure the pre-checks missed (another writer outside this
/// server) is still a 409 on the field, never a 500.
fn unique_to_conflict(err: CoreError) -> AdminError {
    match err {
        CoreError::UniqueViolation { field, .. } => {
            let (name, key) = if field == "slug" {
                ("username", "username")
            } else {
                ("email", "email")
            };
            AdminError::Conflict(format!("another account already uses that {name}")).on_field(key)
        }
        other => other.into(),
    }
}

/// A stored user row as a [`UserRow`].
fn user_row(row: &Object, posts: usize, pages: usize) -> Result<UserRow, AdminError> {
    Ok(UserRow {
        id: row.id.0,
        username: str_field(row, "slug").unwrap_or_default(),
        display_name: str_field(row, "display_name").unwrap_or_default(),
        email: str_field(row, "email").unwrap_or_default(),
        role: role_of(row)?,
        posts,
        pages,
    })
}
