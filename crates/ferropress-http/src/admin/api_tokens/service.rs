//! The API-token service: mint, list and revoke your own tokens, and turn a presented
//! bearer token back into the caller it authenticates. Callable by any admin surface
//! with the caller's [`AuthedUser`]; the store side is [`ferropress_core::api_tokens`],
//! the secret side [`ferropress_auth::api_token`].

use ferropress_auth::api_token;
use ferropress_core::USER_TYPE;
use ferropress_core::api_tokens::{self, ApiTokenRow};
use ferropress_core::error::CoreError;
use ferropress_core::value::{ObjectId, TypeName};

use super::super::session::caller_of;
use super::super::{AdminError, AuthedUser, OnField};
use super::{ApiTokenDto, CreatedToken};
use crate::AppState;

/// The most tokens one user may hold at once. Far above real use (one per agent or
/// machine); it bounds what a compromised session could mint.
pub const MAX_TOKENS_PER_USER: usize = 50;

/// Your tokens, newest first. Any signed-in user.
pub async fn list(state: &AppState, who: &AuthedUser) -> Result<Vec<ApiTokenDto>, AdminError> {
    Ok(api_tokens::list_for_user(state.store.as_ref(), who.id)
        .await?
        .into_iter()
        .map(ApiTokenDto::from)
        .collect())
}

/// Mint a token for yourself, named `name`. The answer carries the secret: this is
/// the only time it is ever shown. Any signed-in user: a token grants exactly what its
/// owner's role grants, never more.
pub async fn create(
    state: &AppState,
    who: &AuthedUser,
    name: &str,
) -> Result<CreatedToken, AdminError> {
    let name = api_tokens::validate_name(name)
        .map_err(|e| AdminError::BadRequest(validation_message(e)))
        .on_field("name")?;
    let held = api_tokens::list_for_user(state.store.as_ref(), who.id)
        .await?
        .len();
    if held >= MAX_TOKENS_PER_USER {
        return Err(AdminError::Conflict(format!(
            "you already have {held} tokens (the most is {MAX_TOKENS_PER_USER}); revoke one first"
        )));
    }
    let minted = api_token::mint();
    let now = state.clock.now_millis();
    let row = api_tokens::create(
        state.store.as_ref(),
        who.id,
        &name,
        &minted.digest,
        &minted.hint,
        now,
    )
    .await?;
    Ok(CreatedToken {
        token: ApiTokenDto::from(row),
        secret: minted.secret,
    })
}

/// Revoke (delete) one of your tokens. Someone else's token, or a missing id, is 404:
/// a user can't learn which token ids exist.
pub async fn revoke(state: &AppState, who: &AuthedUser, id: u64) -> Result<(), AdminError> {
    let id = ObjectId(id);
    match api_tokens::owner_of(state.store.as_ref(), id).await {
        Ok(Some(owner)) if owner == who.id => {}
        Ok(_) | Err(CoreError::NotFound { .. }) => return Err(AdminError::NotFound),
        Err(other) => return Err(AdminError::Internal(other)),
    }
    api_tokens::revoke(state.store.as_ref(), id).await?;
    Ok(())
}

/// The caller a presented token authenticates as: the token's owner, with their role
/// as stored now. A malformed, unknown or revoked token, or one whose owner no longer
/// exists, is [`AdminError::Unauthorized`]; a store fault is [`AdminError::Internal`]
/// (an outage must not look like a bad credential). Records the token's use.
pub async fn authenticate(state: &AppState, secret: &str) -> Result<AuthedUser, AdminError> {
    if !api_token::is_well_formed(secret) {
        return Err(AdminError::Unauthorized);
    }
    let digest = api_token::digest(secret);
    let Some((token, owner)) = api_tokens::find_by_digest(state.store.as_ref(), &digest).await?
    else {
        return Err(AdminError::Unauthorized);
    };
    let user = match state.store.get(&TypeName::from(USER_TYPE), owner).await {
        Ok(user) => user,
        Err(CoreError::NotFound { .. }) => return Err(AdminError::Unauthorized),
        Err(other) => return Err(AdminError::Internal(other)),
    };
    let caller = caller_of(&user)?;
    record_use(state, &token).await;
    Ok(caller)
}

/// Stamp the token's `last_used_at`. Bookkeeping only: a failure is logged, and never
/// turns an authenticated request away.
async fn record_use(state: &AppState, token: &ApiTokenRow) {
    let now = state.clock.now_millis();
    if let Err(e) = api_tokens::record_use(state.store.as_ref(), token, now).await {
        tracing::warn!(error = %e, token = token.id.0, "could not record an API token's use");
    }
}

/// A core validation error's message; any other error's display.
fn validation_message(e: CoreError) -> String {
    match e {
        CoreError::Validation(message) => message,
        other => other.to_string(),
    }
}
