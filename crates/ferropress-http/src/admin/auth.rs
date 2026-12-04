//! Session lifecycle: `login` (verify password → mint token → set cookie),
//! `logout` (revoke the user's sessions → clear cookie), `me` (who the current
//! session belongs to).

use axum::Json;
use axum::extract::State;
use axum::http::HeaderMap;
use axum::http::header::SET_COOKIE;
use axum::response::{AppendHeaders, IntoResponse};
use serde::{Deserialize, Serialize};

use ferropress_auth::{SessionClaims, token, verify_dummy, verify_password};
use ferropress_core::USER_TYPE;
use ferropress_core::error::CoreError;
use ferropress_core::query::{Compare, FilterSpec};
use ferropress_core::role::Role;
use ferropress_core::session::{revoke_sessions, session_gen};
use ferropress_core::value::{TypeName, Value, now_millis};

use super::publish_date::site_zone;
use super::session::{authenticate, role_of};
use super::{AdminError, AdminJson, AuthedUser};
use crate::AppState;
use crate::fields::str_field;

/// Credentials POSTed to `/admin/api/login`.
#[derive(Deserialize)]
pub struct LoginRequest {
    pub username: String,
    pub password: String,
}

/// The safe public shape of the signed-in user (never the password hash).
#[derive(Serialize)]
pub struct UserDto {
    pub id: u64,
    pub username: String,
    pub display_name: String,
    pub role: Role,
}

/// `{ user, timezone }` — the login / `me` response. `timezone` is the site time
/// zone the editor's publish dates are in (see [`super::publish_date`]), so a new,
/// never-saved entry can show and pick dates on the site's clock too.
#[derive(Serialize)]
pub struct SessionResponse {
    pub user: UserDto,
    pub timezone: String,
}

/// `POST /admin/api/login` — verify credentials, mint a session token, set the
/// HttpOnly cookie. On any failure (unknown user OR bad password) returns a single
/// uniform 401 so the response can't be used to probe which usernames exist.
pub async fn login(
    State(state): State<AppState>,
    AdminJson(body): AdminJson<LoginRequest>,
) -> Result<impl IntoResponse, AdminError> {
    let admin = state.admin.as_ref().ok_or(AdminError::Unauthorized)?;

    // Look the user up by login slug (unique, indexed).
    let found = state
        .store
        .filter(FilterSpec {
            type_name: TypeName::from(USER_TYPE),
            field: "slug".to_owned(),
            op: Compare::Eq,
            value: Value::String(body.username.clone()),
            limit: Some(1),
        })
        .await?
        .into_iter()
        .next();

    // Uniform 401 for BOTH an unknown user and a wrong password — same body AND
    // (via `verify_dummy`) same wall-clock: an absent user still pays an Argon2
    // verify, so response latency can't be used to enumerate valid usernames.
    let Some(user) = found else {
        verify_dummy(&body.password);
        return Err(AdminError::Unauthorized);
    };

    // An account with no password yet (created over MCP, waiting for an
    // Administrator to set one) never signs in. It still pays the dummy verify, so
    // it answers like a wrong password and not instantly.
    let hash = str_field(&user, "password_hash").unwrap_or_default();
    if hash.is_empty() {
        verify_dummy(&body.password);
        return Err(AdminError::Unauthorized);
    }
    if !verify_password(&hash, &body.password) {
        return Err(AdminError::Unauthorized);
    }

    let role = role_of(&user)?;
    // The generation comes from the SAME read as the verified hash, so a login
    // racing a password change gets a token the change has already revoked.
    let generation = session_gen(&user).map_err(AdminError::Internal)?;
    let claims = SessionClaims::new(user.id.0, generation, now_millis(), admin.session_ttl_ms);
    let token = token::mint(&claims, &admin.signing_key);
    let cookie = admin.cookie(&token, false);

    let dto = UserDto {
        id: user.id.0,
        username: str_field(&user, "slug").unwrap_or_default(),
        display_name: str_field(&user, "display_name").unwrap_or_default(),
        role,
    };
    Ok((
        AppendHeaders([(SET_COOKIE, cookie)]),
        Json(SessionResponse {
            user: dto,
            timezone: site_zone(&state),
        }),
    ))
}

/// `POST /admin/api/logout` — revoke the caller's sessions and clear the cookie.
///
/// A valid session bumps the user's session generation, which invalidates EVERY
/// cookie issued to that user so far (this browser's, a stolen copy, other
/// devices). Without a valid session there is nothing to revoke, and the call is
/// still a success that clears the cookie (signing out an already-invalid session
/// is a no-op). A store fault is a 500: the client must not believe a session was
/// revoked when it was not.
pub async fn logout(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<impl IntoResponse, AdminError> {
    let admin = state.admin.as_ref().ok_or(AdminError::Unauthorized)?;
    match authenticate(&headers, &state).await {
        Ok(who) => match revoke_sessions(state.store.as_ref(), who.id).await {
            // Deleted since the request was authenticated: nothing left to revoke.
            Ok(_) | Err(CoreError::NotFound { .. }) => {}
            Err(other) => return Err(AdminError::Internal(other)),
        },
        Err(AdminError::Unauthorized) => {}
        Err(other) => return Err(other),
    }
    let cookie = admin.cookie("", true);
    Ok(AppendHeaders([(SET_COOKIE, cookie)]))
}

/// `GET /admin/api/me` — the current session's user, as read by the extractor
/// on this request (a deleted user or a revoked session is already a 401 there).
pub async fn me(State(state): State<AppState>, who: AuthedUser) -> Json<SessionResponse> {
    Json(whoami(&state, who))
}

/// Who `who` is, and the site's time zone: the answer of `/me` and of MCP's
/// `whoami`.
pub(crate) fn whoami(state: &AppState, who: AuthedUser) -> SessionResponse {
    SessionResponse {
        user: UserDto {
            id: who.id.0,
            username: who.username,
            display_name: who.display_name,
            role: who.role,
        },
        timezone: site_zone(state),
    }
}
