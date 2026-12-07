//! The admin **session**: the cookie that carries a signed session token, and the
//! [`AuthedUser`] extractor that turns it back into a caller on every guarded
//! request.
//!
//! A token is signed and self-describing (`ferropress_auth::token`), but it is not
//! trusted on its own. Each request reads the user ONCE and:
//!
//! * rejects the token (401) when the user no longer exists;
//! * rejects it (401) when the user's stored session generation differs from the
//!   one signed into the token, so logout and a password change revoke every
//!   older cookie (see [`ferropress_core::session`]);
//! * authorizes with the user's CURRENT role, so a demotion takes effect on the
//!   next request rather than when the token expires.

use axum::extract::FromRequestParts;
use axum::http::HeaderMap;
use axum::http::header::COOKIE;
use axum::http::request::Parts;

use ferropress_auth::token;
use ferropress_core::USER_TYPE;
use ferropress_core::actor::Credential;
use ferropress_core::error::CoreError;
use ferropress_core::role::Role;
use ferropress_core::session::session_gen;
use ferropress_core::value::{Object, ObjectId, TypeName, now_millis};

use super::{AdminConfig, AdminError, AuthedUser};
use crate::AppState;
use crate::fields::str_field;

/// The name of the session cookie the admin API sets on login and reads on every
/// guarded request.
pub(crate) const SESSION_COOKIE: &str = "fp_session";

impl AdminConfig {
    /// Build a session cookie header value carrying `token`, or (with an empty
    /// value + Max-Age 0) clearing it. Always HttpOnly + SameSite=Strict, scoped to
    /// `/admin`; `Secure` per [`cookie_secure`](Self::cookie_secure).
    pub(super) fn cookie(&self, token: &str, clear: bool) -> String {
        let max_age = if clear { 0 } else { self.session_ttl_ms / 1000 };
        let mut c = format!(
            "{SESSION_COOKIE}={token}; HttpOnly; SameSite=Strict; Path=/admin; Max-Age={max_age}"
        );
        if self.cookie_secure {
            c.push_str("; Secure");
        }
        c
    }
}

impl FromRequestParts<AppState> for AuthedUser {
    type Rejection = AdminError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        authenticate(&parts.headers, state).await
    }
}

/// Resolve the caller from the request's session cookie: verify the token, read
/// the user once, check the session generation, and take the user's current role.
/// A missing/invalid/expired/revoked session, or a deleted user, is
/// [`AdminError::Unauthorized`]; a store fault is [`AdminError::Internal`] (a
/// backend outage must not look like a logout).
pub(super) async fn authenticate(
    headers: &HeaderMap,
    state: &AppState,
) -> Result<AuthedUser, AdminError> {
    // Admin disabled → no session can be valid.
    let admin = state.admin.as_ref().ok_or(AdminError::Unauthorized)?;

    let raw = session_cookie(headers).ok_or(AdminError::Unauthorized)?;
    let claims = token::verify(raw, &admin.signing_key, now_millis())
        .map_err(|_| AdminError::Unauthorized)?;

    let user = match state
        .store
        .get(&TypeName::from(USER_TYPE), ObjectId(claims.sub))
        .await
    {
        Ok(user) => user,
        Err(CoreError::NotFound { .. }) => return Err(AdminError::Unauthorized),
        Err(other) => return Err(AdminError::Internal(other)),
    };
    if session_gen(&user).map_err(AdminError::Internal)? != claims.session_gen {
        return Err(AdminError::Unauthorized);
    }

    caller_of(&user, Credential::Session)
}

/// The caller a stored `User` row authenticates as, with the role as stored NOW and
/// the credential it presented. The one way every credential (a session cookie, an
/// API token) becomes an [`AuthedUser`], so they can't disagree about who the caller
/// is or what they may do: the credential is carried for the record, never consulted.
pub(crate) fn caller_of(user: &Object, credential: Credential) -> Result<AuthedUser, AdminError> {
    Ok(AuthedUser {
        id: user.id,
        role: role_of(user)?,
        username: str_field(user, "slug").unwrap_or_default(),
        display_name: str_field(user, "display_name").unwrap_or_default(),
        credential,
    })
}

/// The session token from the request's `Cookie` header(s). An HTTP/2 client may
/// send each cookie in its own `Cookie` header (RFC 9113 §8.2.3), so every one is
/// searched, not just the first.
fn session_cookie(headers: &HeaderMap) -> Option<&str> {
    headers
        .get_all(COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .find_map(|header| cookie_value(header, SESSION_COOKIE))
}

/// Find `name`'s value in a `Cookie` header (`a=1; b=2`). Returns the raw value
/// slice, or `None` if absent. Tolerant of surrounding whitespace.
fn cookie_value<'a>(header: &'a str, name: &str) -> Option<&'a str> {
    header.split(';').find_map(|pair| {
        let (k, v) = pair.split_once('=')?;
        (k.trim() == name).then(|| v.trim())
    })
}

/// Parse the stored snake_case `role` string into a [`Role`]. A missing/unparseable
/// role is a data-integrity fault (500), not a client error.
pub(super) fn role_of(user: &Object) -> Result<Role, AdminError> {
    let raw = str_field(user, "role").unwrap_or_default();
    serde_json::from_value::<Role>(serde_json::Value::String(raw.clone())).map_err(|_| {
        AdminError::Internal(CoreError::Store(format!(
            "user {} has an unparseable role {raw:?}",
            user.id.0
        )))
    })
}
