//! The signed-in user's **profile**: any role may change their own display name
//! and password. Reading it is `GET /admin/api/me`.
//!
//! A password change needs the current password (a session left open on a shared
//! computer must not be enough to lock its owner out). It signs out every other
//! session, as every password change does ([`set_password_hash`]), and keeps THIS
//! one: the response sets a fresh session cookie at the new generation.

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use axum::http::header::SET_COOKIE;
use axum::response::{AppendHeaders, IntoResponse};
use serde::Deserialize;

use ferropress_auth::{SessionClaims, hash_password, token, verify_password};
use ferropress_core::USER_TYPE;
use ferropress_core::author_slug::{AUTHOR_SLUG_FIELD, slug_after_rename};
use ferropress_core::error::CoreError;
use ferropress_core::session::set_password_hash;
use ferropress_core::users;
use ferropress_core::value::{FieldMap, TypeName, Value, now_millis};

use super::auth::{SessionResponse, UserDto};
use super::publish_date::site_zone;
use super::{AdminError, AdminJson, AuthedUser};
use crate::AppState;
use crate::fields::str_field;

/// `PUT /admin/api/profile` body.
#[derive(Deserialize)]
pub struct UpdateProfile {
    pub display_name: String,
}

/// `PUT /admin/api/profile/password` body.
#[derive(Deserialize)]
pub struct ChangePassword {
    pub current_password: String,
    pub new_password: String,
}

/// `PUT /admin/api/profile` — change your display name. Returns the session user.
pub async fn update(
    State(state): State<AppState>,
    who: AuthedUser,
    AdminJson(body): AdminJson<UpdateProfile>,
) -> Result<Json<SessionResponse>, AdminError> {
    set_display_name(&state, who, &body.display_name)
        .await
        .map(Json)
}

/// Change the caller's own display name (any role; the profile service the admin
/// and MCP both call). Returns the caller as they now stand.
pub async fn set_display_name(
    state: &AppState,
    who: AuthedUser,
    display_name: &str,
) -> Result<SessionResponse, AdminError> {
    let display_name = users::validate_display_name(display_name)?;
    let user_type = TypeName::from(USER_TYPE);
    let row = state.store.get(&user_type, who.id).await?;
    let bio = str_field(&row, "bio").unwrap_or_default();
    let mut patch = FieldMap::from([
        (
            "plaintext".to_owned(),
            Value::String(users::user_plaintext(&display_name, &bio)),
        ),
        (
            "display_name".to_owned(),
            Value::String(display_name.clone()),
        ),
    ]);
    if let Some(slug) = slug_after_rename(state.store.as_ref(), &row, &display_name).await? {
        patch.insert(AUTHOR_SLUG_FIELD.to_owned(), Value::String(slug));
    }
    state.store.update(&user_type, who.id, patch).await?;
    Ok(SessionResponse {
        user: UserDto {
            id: who.id.0,
            username: who.username,
            display_name,
            role: who.role,
        },
        timezone: site_zone(state),
    })
}

/// `PUT /admin/api/profile/password` — change your password (204 + a fresh
/// session cookie). A wrong current password is a 400 on `current_password`, not
/// a 401: the session is still good.
pub async fn change_password(
    State(state): State<AppState>,
    who: AuthedUser,
    AdminJson(body): AdminJson<ChangePassword>,
) -> Result<impl IntoResponse, AdminError> {
    let admin = state.admin.as_ref().ok_or(AdminError::Unauthorized)?;
    users::validate_password(&body.new_password)
        .map_err(|e| AdminError::BadRequest(e.message).on_field("new_password"))?;
    let row = state.store.get(&TypeName::from(USER_TYPE), who.id).await?;
    let hash = str_field(&row, "password_hash").unwrap_or_default();
    if !verify_password(&hash, &body.current_password) {
        return Err(
            AdminError::BadRequest("that isn't your current password".to_owned())
                .on_field("current_password"),
        );
    }
    let new_hash = hash_password(&body.new_password)
        .map_err(|e| AdminError::Internal(CoreError::Store(format!("hashing password: {e}"))))?;
    // Serialized with the Users screen's writes, so an Administrator resetting
    // this password at the same moment can't interleave its session_gen bump.
    let generation = {
        let _guard = state.user_lock.lock().await;
        set_password_hash(state.store.as_ref(), who.id, new_hash).await?
    };
    let claims = SessionClaims::new(who.id.0, generation, now_millis(), admin.session_ttl_ms);
    let cookie = admin.cookie(&token::mint(&claims, &admin.signing_key), false);
    Ok((
        StatusCode::NO_CONTENT,
        AppendHeaders([(SET_COOKIE, cookie)]),
    ))
}
