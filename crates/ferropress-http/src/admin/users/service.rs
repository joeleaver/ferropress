//! The Users service: list, create, change and set the password of accounts,
//! callable by any admin surface (the HTTP handlers in [`super`] and the MCP tools)
//! with the caller's [`AuthedUser`]. Every function needs
//! [`Capability::ManageUsers`] (Administrator); the check is here, never in a
//! handler. Deleting an account is [`delete`] (in `authored`, beside the content
//! it has to reassign).
//!
//! Writes run under [`AppState::user_lock`] and re-check, inside it, that the
//! caller is still an Administrator ([`lock_as_admin`]), so two Administrators
//! demoting each other at once can't both succeed.

use tokio::sync::MutexGuard;

use ferropress_auth::hash_password;
use ferropress_core::USER_TYPE;
use ferropress_core::author_slug::{self, AUTHOR_SLUG_FIELD};
use ferropress_core::error::CoreError;
use ferropress_core::role::{Capability, Role};
use ferropress_core::session::set_password_hash;
use ferropress_core::users::{self, NewUser};
use ferropress_core::value::{FieldMap, Object, ObjectId, TypeName, Value};

use super::super::session::role_of;
use super::super::{AdminError, AuthedUser};
use super::authored;
use super::{UpdateUser, UserList, UserRow};
use crate::AppState;
use crate::fields::str_field;

pub use super::authored::delete;

/// A new account, as a caller asks for it (not yet validated).
pub struct NewAccount<'a> {
    pub username: &'a str,
    /// Defaults to the username.
    pub display_name: Option<&'a str>,
    pub email: &'a str,
    pub role: &'a str,
    /// The first password. `None` creates the account with no password: it can't
    /// sign in until an Administrator sets one ([`set_password`], the admin's Users
    /// screen, or the `set-password` CLI). MCP always passes `None`, so no password
    /// ever travels through an agent.
    pub password: Option<&'a str>,
}

/// Every account, by username.
pub async fn list(state: &AppState, who: &AuthedUser) -> Result<UserList, AdminError> {
    who.require(Capability::ManageUsers)?;
    let rows = state.store.scan(&TypeName::from(USER_TYPE)).await?;
    let counts = authored::count_all(state).await?;
    let mut users = rows
        .iter()
        .map(|row| {
            let (posts, pages) = counts.get(&row.id).copied().unwrap_or((0, 0));
            user_row(row, posts, pages)
        })
        .collect::<Result<Vec<_>, _>>()?;
    users.sort_by(|a, b| a.username.cmp(&b.username));
    Ok(UserList { users })
}

/// Create an account. A taken username or email is a conflict naming the field;
/// any invalid input is a bad request naming it.
pub async fn create(
    state: &AppState,
    who: &AuthedUser,
    account: NewAccount<'_>,
) -> Result<UserRow, AdminError> {
    who.require(Capability::ManageUsers)?;
    let username = users::validate_username(account.username)?;
    let display_name = users::validate_display_name(account.display_name.unwrap_or(&username))?;
    let email = users::validate_email(account.email)?;
    let role = users::parse_role(account.role)?;
    let password_hash = match account.password {
        Some(password) => {
            users::validate_password(password)?;
            // Argon2 is deliberately slow: hash before taking the lock.
            hash(password)?
        }
        None => String::new(),
    };

    let _guard = lock_as_admin(state, who).await?;
    ensure_free(state, "slug", &username, None)
        .await
        .map_err(|e| e.on_field("username"))?;
    ensure_free(state, "email", &email, None)
        .await
        .map_err(|e| e.on_field("email"))?;
    let mut fields = users::new_user_fields(NewUser {
        username,
        display_name,
        email,
        role,
        password_hash,
    });
    author_slug::add_author_slug(state.store.as_ref(), &mut fields).await?;
    let id = state
        .store
        .create(&TypeName::from(USER_TYPE), fields)
        .await
        .map_err(unique_to_conflict)?;
    let row = state.store.get(&TypeName::from(USER_TYPE), id).await?;
    user_row(&row, 0, 0)
}

/// Change a role, display name or email (each field present is changed). Nobody
/// changes their own role, and the last Administrator can't be demoted.
pub async fn update(
    state: &AppState,
    who: &AuthedUser,
    id: u64,
    body: &UpdateUser,
) -> Result<UserRow, AdminError> {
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

    let _guard = lock_as_admin(state, who).await?;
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
            ensure_not_last_admin(state, current_role, "demote")
                .await
                .map_err(|e| e.on_field("role"))?;
            patch.insert("role".to_owned(), Value::String(role.as_str().to_owned()));
        }
    }
    if let Some(name) = display_name {
        if let Some(slug) =
            author_slug::slug_after_rename(state.store.as_ref(), &current, &name).await?
        {
            patch.insert(AUTHOR_SLUG_FIELD.to_owned(), Value::String(slug));
        }
        let bio = str_field(&current, "bio").unwrap_or_default();
        patch.insert(
            "plaintext".to_owned(),
            Value::String(users::user_plaintext(&name, &bio)),
        );
        patch.insert("display_name".to_owned(), Value::String(name));
    }
    if let Some(email) = email {
        ensure_free(state, "email", &email, Some(id))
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
    let (posts, pages) = authored::count_for(state, id).await?;
    user_row(&row, posts, pages)
}

/// Set another user's password; it signs them out everywhere. Your own password
/// is changed from your profile, which asks for the current one, so this refuses
/// `id` = the caller.
pub async fn set_password(
    state: &AppState,
    who: &AuthedUser,
    id: u64,
    password: &str,
) -> Result<(), AdminError> {
    who.require(Capability::ManageUsers)?;
    let id = ObjectId(id);
    if id == who.id {
        return Err(AdminError::BadRequest(
            "change your own password from your profile".to_owned(),
        ));
    }
    users::validate_password(password)?;
    let password_hash = hash(password)?;

    let _guard = lock_as_admin(state, who).await?;
    // Not found for a missing user (set_password_hash would report the same, but
    // checking first keeps a typo'd id from looking like a store fault).
    state.store.get(&TypeName::from(USER_TYPE), id).await?;
    set_password_hash(state.store.as_ref(), id, password_hash).await?;
    Ok(())
}

/// Argon2 `password`.
fn hash(password: &str) -> Result<String, AdminError> {
    hash_password(password)
        .map_err(|e| AdminError::Internal(CoreError::Store(format!("hashing password: {e}"))))
}

/// Take the Users write lock, then re-read the caller: they must still exist and
/// still be an Administrator. The caller's role was read before the lock, and
/// another Administrator may have demoted them since.
pub(super) async fn lock_as_admin<'a>(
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

/// Refuse (conflict) to take the Administrator role away from a user whose role
/// is `role` when they are the only Administrator. `verb` names the action.
pub(super) async fn ensure_not_last_admin(
    state: &AppState,
    role: Role,
    verb: &str,
) -> Result<(), AdminError> {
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

/// Conflict when another user (not `except`) already has `value` in the unique
/// `field`.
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
/// server) is still a conflict on the field, never an internal fault.
fn unique_to_conflict(err: CoreError) -> AdminError {
    match err {
        CoreError::UniqueViolation { field, .. } => {
            if field == AUTHOR_SLUG_FIELD {
                // Taken between the free-slug check and the write, by a writer outside the
                // user lock (the CLI, another instance): nothing about the input was wrong.
                return AdminError::Conflict(
                    "another account was given the same author address at the same moment; try again"
                        .to_owned(),
                );
            }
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

/// A stored user row as a [`UserRow`] (never the password hash; only whether
/// there is one).
fn user_row(row: &Object, posts: usize, pages: usize) -> Result<UserRow, AdminError> {
    Ok(UserRow {
        id: row.id.0,
        username: str_field(row, "slug").unwrap_or_default(),
        display_name: str_field(row, "display_name").unwrap_or_default(),
        author_slug: author_slug::author_slug_of(row)
            .unwrap_or_default()
            .to_owned(),
        email: str_field(row, "email").unwrap_or_default(),
        role: role_of(row)?,
        password_set: str_field(row, "password_hash").is_some_and(|h| !h.is_empty()),
        posts,
        pages,
    })
}
