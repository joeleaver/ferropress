//! Provisioning the first administrator of a fresh site from deployment
//! configuration (the server's `FERROPRESS_BOOTSTRAP_ADMIN_*` secrets), so a
//! hosted install with no shell can still get its first account.
//!
//! [`provision_first_admin`] is THE entry point. It runs at `serve` startup,
//! against whichever store backend is configured, and creates the account only
//! when the store has no users at all. It never changes an existing user: a
//! store with any user, admin or not, is left exactly as it is.
//!
//! # Exactly one bootstrap admin, never half-made, never locked out
//!
//! The store port has no transactions and no "create if the type is empty"
//! verb, so the step is built from the one atomic primitive both adapters
//! enforce at the store, the `@unique` constraint, in five steps:
//!
//! 1. **Any user?** If the store holds a user, drop any leftover claim (see
//!    "Releasing the claim" below) and stop ([`FirstAdmin::UsersExist`]). This
//!    read only saves later boots from writing; it is not what makes a race
//!    safe.
//! 2. **Claim.** Create the `Setting` row [`BOOTSTRAP_CLAIM_KEY`] (its `key` is
//!    `@unique`) whose value names the configured username. Of any number of
//!    starts racing here, exactly one creates it. A start that finds it
//!    already there reads the name it holds: the same name means the claim is
//!    its own configuration's (a concurrent start, or an earlier start that
//!    stopped before step 4), so it carries on under that claim; another name
//!    means a start configured with a DIFFERENT bootstrap user holds the claim,
//!    so this one creates nothing ([`BootstrapError::ClaimedForOther`], unless
//!    by then the store has users, which is [`FirstAdmin::UsersExist`]).
//! 3. **Re-check.** Read the users again, now that the claim is held. If any
//!    exists, release the claim and stop ([`FirstAdmin::UsersExist`]). A user
//!    under the claimed username itself is the same outcome (a concurrent
//!    start with this configuration got there first), so the re-check is
//!    simply "any user".
//! 4. **Create the user** under the claimed username. `User.slug` (the
//!    username) and `User.email` are `@unique`, so of the starts that reach
//!    this step with the one claimed name, exactly one row lands; the others
//!    get a `UniqueViolation`, which means the user exists:
//!    [`FirstAdmin::UsersExist`].
//! 5. **Release the claim**: delete the claim row (by the id this start
//!    created or found it under, so a later claim is never deleted by
//!    mistake). Gone already is fine: a concurrent start sharing the claim
//!    released it first.
//!
//! # Releasing the claim
//!
//! A claim that outlived its bootstrap would lock a store out: delete every
//! user later, start with a different bootstrap username, and step 2 would
//! fail forever, with no shell on a hosted install to delete the row. So the
//! claim is released once a user exists. That is safe because of two
//! orderings:
//!
//! * **A claim is only ever released after a user was seen to exist**: the
//!   user is created (step 4), or read (steps 1 and 3, and the "another name,
//!   but users exist" branch of step 2), BEFORE the delete.
//! * **Every claimant re-checks AFTER claiming** (step 3).
//!
//! A start that wins a claim released by another can only create its row after
//! that delete, so its re-check runs after the delete, which runs after a user
//! existed: it sees that user and creates nothing. And while a claim is held,
//! `@unique` keeps every differently-configured start out. So at most one
//! bootstrap account is created per store that had no users, however the
//! starts interleave; a store whose users were all deleted later is "no
//! users" again and bootstraps afresh.
//!
//! # A start that stops part-way
//!
//! * Stopped between steps 2 and 4: the claim stays, with no user. The next
//!   start with the same username finds its own claim and finishes the job. A
//!   start with a different username fails with
//!   [`BootstrapError::ClaimedForOther`], naming the claimed username: restart
//!   with that username, or create any user some other way (`create-user`),
//!   after which the next start finds users and drops the claim in step 1.
//! * Stopped between steps 4 and 5: the user exists, so the next start with
//!   any configuration stops at step 1 and drops the claim there.
//!
//! # What the claim cannot cover
//!
//! The user checks are reads, so a user created at the same moment by a path
//! that is not bootstrap (the `create-user` command run against a shared
//! remote store while a server starts) can land alongside the bootstrap
//! admin. Bootstrap still creates only its one account and touches no other;
//! closing that window would need the store to commit "the type is empty" and
//! a create atomically, which neither adapter offers.

use crate::error::CoreError;
use crate::query::{Compare, FilterSpec};
use crate::role::Role;
use crate::store::RhypeStore;
use crate::users::{NewUser, new_user_fields};
use crate::value::{FieldMap, Object, ObjectId, TypeName, Value};
use crate::{SETTING_TYPE, USER_TYPE};

/// The `Setting` key of the bootstrap claim (see the module docs). Its value
/// is the claimed username, JSON-encoded like every `Setting` value.
pub const BOOTSTRAP_CLAIM_KEY: &str = "core.bootstrap_admin";

/// How many times a claim that vanished between the failed create and the read
/// is tried again before giving up. It vanishes when the start holding it
/// releases it in that moment; each release follows a created user, so more
/// than a retry or two means something else keeps deleting it.
const CLAIM_ATTEMPTS: usize = 3;

/// What one [`provision_first_admin`] call did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FirstAdmin {
    /// The store already has a user (possibly one a concurrent start created):
    /// nothing was written to any user.
    UsersExist,
    /// This call created the administrator with this id.
    Created(ObjectId),
}

/// Why [`provision_first_admin`] created nothing and is not a normal outcome.
#[derive(Debug, thiserror::Error)]
pub enum BootstrapError {
    /// The store failed.
    #[error(transparent)]
    Store(#[from] CoreError),
    /// The caller's account builder failed (e.g. hashing the password).
    #[error("preparing the bootstrap admin: {0}")]
    Build(String),
    /// The builder returned an account that is not an administrator named
    /// `username` (a caller bug: the claim would not describe the row).
    #[error("the bootstrap account must be an administrator named {username:?}")]
    NotTheClaimedAdmin { username: String },
    /// Another start, configured with a different bootstrap username, claimed
    /// the bootstrap first (and is running, or stopped before creating its
    /// user), and no user exists yet.
    #[error(
        "the bootstrap admin of this store is claimed for username {claimed:?}, \
         but this server is configured with {configured:?}; every server sharing \
         the store must use the same bootstrap username. If no start with \
         {claimed:?} is running (one stopped part-way), start with that username \
         to finish the bootstrap, or create any user with `create-user`; the next \
         start then drops the claim"
    )]
    ClaimedForOther { claimed: String, configured: String },
    /// The claim row's value is not a JSON string (it was edited by hand).
    #[error("the {BOOTSTRAP_CLAIM_KEY} setting holds {0:?}, not a JSON-encoded username")]
    ClaimUnreadable(String),
}

/// Create the first administrator, named `username`, unless the store has any
/// user (see the module docs for why this is race-safe). `build` makes the
/// account (validated, password already hashed); it is called only when the
/// store has no users, and before anything is written, so a failing build
/// writes nothing.
pub async fn provision_first_admin<F>(
    store: &dyn RhypeStore,
    username: &str,
    build: F,
) -> Result<FirstAdmin, BootstrapError>
where
    F: FnOnce() -> Result<NewUser, String>,
{
    // Step 1.
    if users_exist(store).await? {
        return users_found(store).await;
    }
    let user = build().map_err(BootstrapError::Build)?;
    if user.username != username || user.role != Role::Administrator {
        return Err(BootstrapError::NotTheClaimedAdmin {
            username: username.to_owned(),
        });
    }

    // Step 2.
    let claim_id = match claim(store, username).await? {
        Claim::Held(id) => id,
        Claim::Other(claimed) => {
            // A start configured differently holds the claim. If the store has
            // users by now, this start has nothing to do.
            if users_exist(store).await? {
                return users_found(store).await;
            }
            return Err(BootstrapError::ClaimedForOther {
                claimed,
                configured: username.to_owned(),
            });
        }
    };

    // Step 3: the re-check after claiming that makes releasing safe.
    if users_exist(store).await? {
        release(store, claim_id).await?;
        return Ok(FirstAdmin::UsersExist);
    }

    // Step 4. On a store error the claim stays, as if this start had stopped
    // here: the next start with this username finishes the job.
    let mut fields = new_user_fields(user);
    crate::author_slug::add_author_slug(store, &mut fields).await?;
    let outcome = match store.create(&TypeName::from(USER_TYPE), fields).await {
        Ok(id) => FirstAdmin::Created(id),
        // The username or email is taken: that row is a user, so the store
        // has users now (a concurrent start with the same claim created it).
        Err(CoreError::UniqueViolation { .. }) => FirstAdmin::UsersExist,
        Err(e) => return Err(e.into()),
    };

    // Step 5: a user exists, so the claim can go.
    release(store, claim_id).await?;
    Ok(outcome)
}

/// The store was seen to hold users: drop any leftover claim (one whose start
/// stopped after creating its user, or whose user was made by `create-user`
/// after an interrupted bootstrap) and report [`FirstAdmin::UsersExist`].
/// Safe for the reason in the module docs: a user existed before the delete.
async fn users_found(store: &dyn RhypeStore) -> Result<FirstAdmin, BootstrapError> {
    for row in claim_rows(store).await? {
        release(store, row.id).await?;
    }
    Ok(FirstAdmin::UsersExist)
}

/// Delete the claim row `id`; already gone (released by a concurrent start
/// that shared the claim) is not an error.
///
/// The row is read back first and deleted only while it is still the claim:
/// an id this start remembered must never cost an unrelated `Setting` (for
/// instance if the store handed a released id out again).
async fn release(store: &dyn RhypeStore, id: ObjectId) -> Result<(), BootstrapError> {
    let setting = TypeName::from(SETTING_TYPE);
    match store.get(&setting, id).await {
        Ok(row) if is_claim_row(&row) => {}
        Ok(_) | Err(CoreError::NotFound { .. }) => return Ok(()),
        Err(e) => return Err(e.into()),
    }
    match store.delete(&setting, id).await {
        Ok(()) | Err(CoreError::NotFound { .. }) => Ok(()),
        Err(e) => Err(e.into()),
    }
}

/// Whether the store holds any `User` row. A full scan rather than a filter:
/// a filter on a field would miss a row that lacks it, and this runs only at
/// startup while the bootstrap secrets are set.
pub async fn users_exist(store: &dyn RhypeStore) -> Result<bool, CoreError> {
    Ok(!store.scan(&TypeName::from(USER_TYPE)).await?.is_empty())
}

/// Who holds the bootstrap claim, as [`claim`] found it.
enum Claim {
    /// This start's configuration holds the claim, in the row with this id
    /// (created by this call, or found naming the same username).
    Held(ObjectId),
    /// A start configured with this other username holds it.
    Other(String),
}

/// Take the bootstrap claim for `username`, or read who holds it.
async fn claim(store: &dyn RhypeStore, username: &str) -> Result<Claim, BootstrapError> {
    let encoded = serde_json::to_string(username).map_err(CoreError::from)?;
    for _ in 0..CLAIM_ATTEMPTS {
        let mut fields = FieldMap::new();
        fields.insert(
            "key".to_owned(),
            Value::String(BOOTSTRAP_CLAIM_KEY.to_owned()),
        );
        fields.insert("value".to_owned(), Value::String(encoded.clone()));
        fields.insert("autoload".to_owned(), Value::Bool(false));
        match store.create(&TypeName::from(SETTING_TYPE), fields).await {
            Ok(id) => return Ok(Claim::Held(id)),
            Err(CoreError::UniqueViolation { .. }) => {}
            Err(e) => return Err(e.into()),
        }
        if let Some(row) = claim_rows(store).await?.into_iter().next() {
            let holder = claim_name(&row)?;
            return Ok(if holder == username {
                Claim::Held(row.id)
            } else {
                Claim::Other(holder)
            });
        }
        // The claim was released between our create and the read: try again.
    }
    Err(CoreError::Store(format!(
        "the {BOOTSTRAP_CLAIM_KEY} setting kept disappearing while it was being claimed"
    ))
    .into())
}

/// The username the bootstrap claim names, or `None` when there is no claim.
pub async fn claim_holder(store: &dyn RhypeStore) -> Result<Option<String>, BootstrapError> {
    match claim_rows(store).await?.into_iter().next() {
        Some(row) => claim_name(&row).map(Some),
        None => Ok(None),
    }
}

/// The bootstrap claim row(s): at most one, since the key is `@unique`.
async fn claim_rows(store: &dyn RhypeStore) -> Result<Vec<Object>, CoreError> {
    store
        .filter(FilterSpec {
            type_name: TypeName::from(SETTING_TYPE),
            field: "key".to_owned(),
            op: Compare::Eq,
            value: Value::String(BOOTSTRAP_CLAIM_KEY.to_owned()),
            limit: None,
        })
        .await
}

/// Whether `row` is the bootstrap claim (a `Setting` keyed [`BOOTSTRAP_CLAIM_KEY`]).
fn is_claim_row(row: &Object) -> bool {
    matches!(row.get("key"), Some(Value::String(key)) if key == BOOTSTRAP_CLAIM_KEY)
}

/// The username a claim row names.
fn claim_name(row: &Object) -> Result<String, BootstrapError> {
    let raw = match row.get("value") {
        Some(Value::String(raw)) => raw,
        other => return Err(BootstrapError::ClaimUnreadable(format!("{other:?}"))),
    };
    serde_json::from_str::<String>(raw).map_err(|_| BootstrapError::ClaimUnreadable(raw.clone()))
}
