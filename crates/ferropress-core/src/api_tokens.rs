//! **API tokens** at the store level: the `ApiToken` rows behind per-user bearer
//! credentials (MCP clients first; WordPress calls these application passwords).
//!
//! Minting and hashing are `ferropress_auth::api_token`; this module only stores and
//! finds what that produces. A row keeps the token's SHA-256 `digest` (`@unique`, the
//! lookup key), a `hint` (the first characters, for lists), the owner's chosen `name`,
//! `created_at` and `last_used_at`. Its `user` link is `@on_delete(cascade)`, so
//! deleting a user deletes their tokens.
//!
//! A token authenticates AS its user: every request reads the user's role as stored
//! then, so a demotion or deletion takes effect at once. A token is independent of the
//! user's password and admin sessions (as WordPress application passwords are): a
//! password change or a logout leaves it working, and it is revoked by deleting it.
//!
//! Schema: `ApiToken` is an additive type. The embedded store's open-time reconcile
//! adds it; a remote rhypedb server, whose schema must match exactly, needs the type
//! added before this build connects (see `ferropress-schema-sdl`).

use std::collections::HashMap;

use crate::API_TOKEN_TYPE;
use crate::error::{CoreError, Result};
use crate::id_fence::delete_retiring_id;
use crate::query::{Compare, Edge, FilterSpec};
use crate::store::RhypeStore;
use crate::value::{FieldMap, Object, ObjectId, TypeName, Value};

/// The most tokens one user may hold. Far above real use (one per agent or machine);
/// it bounds what a stolen session could mint. Checked before each mint, so two mints
/// racing at the cap can each pass: a bound against abuse, not an exact quota.
pub const MAX_TOKENS_PER_USER: usize = 50;

/// The longest token name accepted, in characters.
pub const MAX_NAME_CHARS: usize = 100;

/// `last_used_at` is written at most once per this many milliseconds per token, so a
/// busy client doesn't turn every request into a store write (and a change event).
pub const LAST_USED_GRANULARITY_MS: i64 = 60_000;

/// One stored token, as an owner or the admin sees it. Never carries the secret.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApiTokenRow {
    pub id: ObjectId,
    pub name: String,
    /// The token's first characters, e.g. `fpat_k3J9xQ…`.
    pub hint: String,
    pub created_at: Option<i64>,
    /// When the token last authenticated a request (to within
    /// [`LAST_USED_GRANULARITY_MS`]); `None` if never.
    pub last_used_at: Option<i64>,
}

/// Check and normalize a token name: trimmed, 1 to [`MAX_NAME_CHARS`] characters, no
/// control characters.
pub fn validate_name(raw: &str) -> Result<String> {
    let name = raw.trim();
    if name.is_empty() {
        return Err(CoreError::Validation("a token needs a name".to_owned()));
    }
    if name.chars().count() > MAX_NAME_CHARS {
        return Err(CoreError::Validation(format!(
            "a token name is at most {MAX_NAME_CHARS} characters"
        )));
    }
    if name.chars().any(char::is_control) {
        return Err(CoreError::Validation(
            "a token name can't contain control characters".to_owned(),
        ));
    }
    Ok(name.to_owned())
}

/// Why [`issue`] refused to store a token.
#[derive(Debug, thiserror::Error)]
pub enum IssueError {
    /// The name failed [`validate_name`]; the message says why.
    #[error("{0}")]
    Name(String),
    /// The user already holds [`MAX_TOKENS_PER_USER`] tokens.
    #[error("you already have {held} tokens (the most is {MAX_TOKENS_PER_USER}); revoke one first")]
    TooMany { held: usize },
    /// The store failed.
    #[error(transparent)]
    Store(#[from] CoreError),
}

/// Issue a token to `user`: check the name and the user's holdings, then store it.
/// The one path every surface mints through (the Profile route, the CLI). `digest`
/// and `hint` come from `ferropress_auth::api_token::mint`.
pub async fn issue(
    store: &dyn RhypeStore,
    user: ObjectId,
    raw_name: &str,
    digest: &str,
    hint: &str,
    now: i64,
) -> std::result::Result<ApiTokenRow, IssueError> {
    let name = validate_name(raw_name).map_err(|e| match e {
        CoreError::Validation(message) => IssueError::Name(message),
        other => IssueError::Store(other),
    })?;
    let held = list_for_user(store, user).await?.len();
    if held >= MAX_TOKENS_PER_USER {
        return Err(IssueError::TooMany { held });
    }
    Ok(create(store, user, &name, digest, hint, now).await?)
}

/// Store a token for `user`. `name` must already have passed [`validate_name`];
/// `digest` and `hint` come from `ferropress_auth::api_token::mint`. If linking the
/// row to its user fails (the user was deleted meanwhile), the row is removed again.
async fn create(
    store: &dyn RhypeStore,
    user: ObjectId,
    name: &str,
    digest: &str,
    hint: &str,
    now: i64,
) -> Result<ApiTokenRow> {
    let fields: FieldMap = HashMap::from([
        ("token_digest".to_owned(), Value::String(digest.to_owned())),
        ("name".to_owned(), Value::String(name.to_owned())),
        ("hint".to_owned(), Value::String(hint.to_owned())),
        ("created_at".to_owned(), Value::DateTime(now)),
    ]);
    let id = store.create(&token_type(), fields).await?;
    if let Err(e) = store.link(&user_edge(id), user, FieldMap::new()).await {
        // An unlinked row can never authenticate anyone (see `find_by_digest`), so a
        // failed removal leaves dead data, not a credential; say so in the error.
        return Err(match delete_retiring_id(store, &token_type(), id).await {
            Ok(()) => e,
            Err(rollback) => CoreError::Store(format!(
                "{e} (and removing the unlinked token {} failed: {rollback})",
                id.0
            )),
        });
    }
    Ok(ApiTokenRow {
        id,
        name: name.to_owned(),
        hint: hint.to_owned(),
        created_at: Some(now),
        last_used_at: None,
    })
}

/// Every token `user` owns, newest first.
pub async fn list_for_user(store: &dyn RhypeStore, user: ObjectId) -> Result<Vec<ApiTokenRow>> {
    let rows = store.scan(&token_type()).await?;
    let ids: Vec<ObjectId> = rows.iter().map(|o| o.id).collect();
    let owners = store
        .get_links_many(&token_type(), &ids, USER_FIELD)
        .await?;
    let mut mine: Vec<ApiTokenRow> = rows
        .iter()
        .zip(owners)
        .filter(|(_, owners)| owners.contains(&user))
        .map(|(obj, _)| row_of(obj))
        .collect();
    mine.sort_by_key(|t| std::cmp::Reverse((t.created_at, t.id)));
    Ok(mine)
}

/// The user token `id` belongs to; `None` for a row with no owner. `NotFound` if there
/// is no such token.
pub async fn owner_of(store: &dyn RhypeStore, id: ObjectId) -> Result<Option<ObjectId>> {
    store.get(&token_type(), id).await?;
    Ok(store
        .get_links(&user_edge(id))
        .await?
        .first()
        .map(|(user, _)| *user))
}

/// Delete token `id`, retiring its id ([`crate::id_fence`]): a revoke sent later from a
/// list read before this one can never take a token minted since. `NotFound` if there is
/// no such token.
pub async fn revoke(store: &dyn RhypeStore, id: ObjectId) -> Result<()> {
    delete_retiring_id(store, &token_type(), id).await
}

/// The token whose digest is `digest`, with its owner. `None` when no token has that
/// digest, or the row has no owner (it can't authenticate anyone).
pub async fn find_by_digest(
    store: &dyn RhypeStore,
    digest: &str,
) -> Result<Option<(ApiTokenRow, ObjectId)>> {
    let found = store
        .filter(FilterSpec {
            type_name: token_type(),
            field: "token_digest".to_owned(),
            op: Compare::Eq,
            value: Value::String(digest.to_owned()),
            limit: Some(1),
        })
        .await?;
    let Some(obj) = found.first() else {
        return Ok(None);
    };
    let owner = store.get_links(&user_edge(obj.id)).await?;
    Ok(owner.first().map(|(user, _)| (row_of(obj), *user)))
}

/// Token `id`, with its owner. `None` when there is no such token (it was revoked), or the
/// row has no owner (it can't authenticate anyone).
pub async fn find(store: &dyn RhypeStore, id: ObjectId) -> Result<Option<(ApiTokenRow, ObjectId)>> {
    let obj = match store.get(&token_type(), id).await {
        Ok(obj) => obj,
        Err(CoreError::NotFound { .. }) => return Ok(None),
        Err(other) => return Err(other),
    };
    let owner = store.get_links(&user_edge(id)).await?;
    Ok(owner.first().map(|(user, _)| (row_of(&obj), *user)))
}

/// Record that `token` authenticated a request at `now`, unless it already did within
/// [`LAST_USED_GRANULARITY_MS`].
pub async fn record_use(store: &dyn RhypeStore, token: &ApiTokenRow, now: i64) -> Result<()> {
    if token
        .last_used_at
        .is_some_and(|last| now - last < LAST_USED_GRANULARITY_MS)
    {
        return Ok(());
    }
    let patch = HashMap::from([("last_used_at".to_owned(), Value::DateTime(now))]);
    store.update(&token_type(), token.id, patch).await
}

/// The `ApiToken` field linking a token to its `User`.
const USER_FIELD: &str = "user";

fn token_type() -> TypeName {
    TypeName::from(API_TOKEN_TYPE)
}

fn user_edge(id: ObjectId) -> Edge {
    Edge {
        type_name: token_type(),
        id,
        field: USER_FIELD.to_owned(),
    }
}

fn row_of(obj: &Object) -> ApiTokenRow {
    let text = |field: &str| match obj.get(field) {
        Some(Value::String(s)) => s.clone(),
        _ => String::new(),
    };
    let time = |field: &str| match obj.get(field) {
        Some(Value::DateTime(ms)) => Some(*ms),
        _ => None,
    };
    ApiTokenRow {
        id: obj.id,
        name: text("name"),
        hint: text("hint"),
        created_at: time("created_at"),
        last_used_at: time("last_used_at"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_trimmed_and_bounded() {
        assert_eq!(validate_name("  laptop agent ").unwrap(), "laptop agent");
        assert!(validate_name("   ").is_err());
        assert!(validate_name(&"x".repeat(MAX_NAME_CHARS)).is_ok());
        assert!(validate_name(&"x".repeat(MAX_NAME_CHARS + 1)).is_err());
        assert!(validate_name("a\u{7}b").is_err());
        // Counted in characters, not bytes.
        assert!(validate_name(&"é".repeat(MAX_NAME_CHARS)).is_ok());
    }
}
