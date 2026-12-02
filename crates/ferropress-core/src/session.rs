//! Per-user **session generation**: the stored value that lets a signed, stateless
//! admin session token be revoked.
//!
//! A session token (see `ferropress-auth`) carries the user's `session_gen` as it
//! stood at login. The admin request extractor re-reads the user on every request
//! and rejects a token whose generation differs from the stored one. Changing the
//! stored value therefore invalidates every token issued before the change, on
//! every device, at once. That happens on logout ([`revoke_sessions`]) and on any
//! password change ([`set_password_hash`], the one way to write a new password).
//!
//! # Values
//!
//! A user row written before this field existed has no `session_gen`; it reads as
//! `0` ([`session_gen`]). The schema change is additive, so no backfill is
//! needed: the embedded store's open-time reconcile adds the field, and a remote
//! rhypedb server (exact schema match, see `ferropress-store-remote`'s
//! `schema_check`) must have `session_gen` added to its schema before upgrading.
//!
//! A new generation is a fresh random non-zero value that differs from the current
//! one, not `current + 1`. The store port has no compare-and-swap, so two
//! concurrent revocations would both read `n` and both write `n + 1`, and a token
//! minted from the first write would survive the second. With a random value each
//! write is distinct, so a token minted from ANY value read before a write is
//! invalid after it. A password change writes the new hash and the new generation
//! in ONE update, so a login that verified the old password (and read the old
//! generation from the same row) can never outlive the change.

use std::collections::HashMap;

use crate::USER_TYPE;
use crate::error::{CoreError, Result};
use crate::store::RhypeStore;
use crate::value::{Object, ObjectId, TypeName, Value};

/// The `User` field holding the session generation (SDL: `session_gen: u64`).
pub const SESSION_GEN_FIELD: &str = "session_gen";

/// The `User` field holding the Argon2 password hash.
const PASSWORD_HASH_FIELD: &str = "password_hash";

/// The stored session generation of `user`. A row with no value (written before
/// the field existed, or never revoked) is generation `0`. Any other value shape is
/// a data-integrity fault, reported rather than read as `0`: reading it as `0`
/// would quietly re-validate every token minted at generation `0`.
pub fn session_gen(user: &Object) -> Result<u64> {
    match user.get(SESSION_GEN_FIELD) {
        None | Some(Value::Null) => Ok(0),
        Some(Value::U64(generation)) => Ok(*generation),
        Some(other) => Err(CoreError::TypeMismatch {
            type_name: USER_TYPE.to_owned(),
            field: SESSION_GEN_FIELD.to_owned(),
            detail: format!("expected u64, found {other:?}"),
        }),
    }
}

/// Invalidate every session token issued to `user` so far (logout). Returns the
/// new generation. Errors `NotFound` if the user does not exist.
pub async fn revoke_sessions(store: &dyn RhypeStore, user: ObjectId) -> Result<u64> {
    let next = next_gen(store, user).await?;
    let patch = HashMap::from([(SESSION_GEN_FIELD.to_owned(), Value::U64(next))]);
    store
        .update(&TypeName::from(USER_TYPE), user, patch)
        .await?;
    Ok(next)
}

/// Store `password_hash` (an Argon2 PHC string, from
/// `ferropress_auth::hash_password`) as `user`'s password and, in the same
/// update, invalidate every session token issued to `user` so far. This is the one
/// way to change a password: a password change that left old sessions alive would
/// let whoever held the old password keep using it. Returns the new generation, so
/// a caller who changed their OWN password can be issued a fresh session at it.
pub async fn set_password_hash(
    store: &dyn RhypeStore,
    user: ObjectId,
    password_hash: String,
) -> Result<u64> {
    let next = next_gen(store, user).await?;
    let patch = HashMap::from([
        (PASSWORD_HASH_FIELD.to_owned(), Value::String(password_hash)),
        (SESSION_GEN_FIELD.to_owned(), Value::U64(next)),
    ]);
    store
        .update(&TypeName::from(USER_TYPE), user, patch)
        .await?;
    Ok(next)
}

/// Read `user`'s current generation and pick a new one.
async fn next_gen(store: &dyn RhypeStore, user: ObjectId) -> Result<u64> {
    let row = store.get(&TypeName::from(USER_TYPE), user).await?;
    Ok(fresh_gen(session_gen(&row)?, random_u64))
}

/// A generation that is neither `0` (the value of a never-revoked row) nor
/// `current`, drawn from `random`.
fn fresh_gen(current: u64, mut random: impl FnMut() -> u64) -> u64 {
    loop {
        let candidate = random();
        if candidate != 0 && candidate != current {
            return candidate;
        }
    }
}

/// 64 random bits from the OS generator (a v4 UUID is 122 random bits; its low
/// half carries 62 of them).
fn random_u64() -> u64 {
    uuid::Uuid::new_v4().as_u64_pair().1
}

#[cfg(test)]
mod tests {
    use super::*;

    fn user_with(field: Option<Value>) -> Object {
        let mut fields = HashMap::new();
        if let Some(v) = field {
            fields.insert(SESSION_GEN_FIELD.to_owned(), v);
        }
        Object {
            type_name: TypeName::from(USER_TYPE),
            id: ObjectId(7),
            fields,
        }
    }

    #[test]
    fn a_row_without_a_generation_is_generation_zero() {
        assert_eq!(session_gen(&user_with(None)).unwrap(), 0);
        assert_eq!(session_gen(&user_with(Some(Value::Null))).unwrap(), 0);
    }

    #[test]
    fn a_stored_generation_is_read_back() {
        assert_eq!(session_gen(&user_with(Some(Value::U64(41)))).unwrap(), 41);
    }

    #[test]
    fn a_wrongly_typed_generation_is_an_error_not_zero() {
        let err = session_gen(&user_with(Some(Value::I64(0)))).unwrap_err();
        assert!(
            matches!(err, CoreError::TypeMismatch { ref field, .. } if field == SESSION_GEN_FIELD),
            "{err:?}"
        );
    }

    #[test]
    fn a_fresh_generation_skips_zero_and_the_current_value() {
        let mut draws = [0, 5, 5, 9].into_iter();
        assert_eq!(fresh_gen(5, || draws.next().unwrap()), 9);
    }

    #[test]
    fn fresh_generations_differ() {
        let a = fresh_gen(0, random_u64);
        let b = fresh_gen(a, random_u64);
        assert_ne!(a, 0);
        assert_ne!(a, b);
    }
}
