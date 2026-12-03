//! Provisioning the first administrator of a fresh site from deployment
//! configuration (the server's `FERROPRESS_BOOTSTRAP_ADMIN_*` secrets), so a
//! hosted install with no shell can still get its first account.
//!
//! [`provision_first_admin`] is THE entry point. It runs at `serve` startup,
//! against whichever store backend is configured, and creates the account only
//! when the store has no users at all. It never changes an existing user: a
//! store with any user, admin or not, is left exactly as it is.
//!
//! # Exactly one bootstrap admin, never half-made
//!
//! The store port has no transactions and no "create if the type is empty"
//! verb, so the step is built from the one atomic primitive both adapters
//! enforce at the store, the `@unique` constraint, in three steps:
//!
//! 1. **Any user?** If the store holds a user, stop ([`FirstAdmin::UsersExist`]).
//!    This read only saves later boots from writing; it is not what makes a
//!    race safe.
//! 2. **Claim.** Create the `Setting` row [`BOOTSTRAP_CLAIM_KEY`] (its `key` is
//!    `@unique`) whose value names the configured username. Of any number of
//!    starts racing here, exactly one creates it. A start that finds it
//!    already there reads the name it holds: the same name means the claim is
//!    its own configuration's (a concurrent start, or an earlier start that
//!    stopped before step 3), so it carries on; another name means a start
//!    configured with a DIFFERENT bootstrap user won the claim, so this one
//!    creates nothing ([`BootstrapError::ClaimedForOther`], unless by then the
//!    store has users, which is [`FirstAdmin::UsersExist`]).
//! 3. **Create the user** under the claimed username. `User.slug` (the
//!    username) and `User.email` are `@unique`, so of the starts that reach
//!    this step with the one claimed name, exactly one row lands; the others
//!    get a `UniqueViolation`, which means the user exists:
//!    [`FirstAdmin::UsersExist`].
//!
//! So however many starts race, with whatever configurations, bootstrap
//! creates at most one account, and only ever the claimed username. A start
//! that dies between steps 2 and 3 leaves a claim and no user; the next start
//! with the same configuration finds its own claim and finishes the job, so
//! nothing is ever left half-made. The claim row stays after the user exists;
//! like the seed marker it is a `Setting` key the settings overlay never reads.
//!
//! # What the claim cannot cover
//!
//! Step 1 is a read, so a user created at the same moment by a path that is
//! not bootstrap (the `create-user` command run against a shared remote store
//! while a server starts) can land alongside the bootstrap admin. Bootstrap
//! still creates only its one account and touches no other; closing that
//! window would need the store to commit "the type is empty" and a create
//! atomically, which neither adapter offers.

use crate::error::CoreError;
use crate::query::{Compare, FilterSpec};
use crate::role::Role;
use crate::store::RhypeStore;
use crate::users::{NewUser, new_user_fields};
use crate::value::{FieldMap, ObjectId, TypeName, Value};
use crate::{SETTING_TYPE, USER_TYPE};

/// The `Setting` key of the bootstrap claim (see the module docs). Its value
/// is the claimed username, JSON-encoded like every `Setting` value.
pub const BOOTSTRAP_CLAIM_KEY: &str = "core.bootstrap_admin";

/// How many times a claim that vanished between the failed create and the read
/// is tried again before giving up. It only vanishes if someone deletes it
/// during a start, so more than one retry means something is deleting it.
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
    /// the bootstrap first, and no user exists yet.
    #[error(
        "the bootstrap admin of this store is claimed for username {claimed:?}, \
         but this server is configured with {configured:?}; every server sharing \
         the store must use the same bootstrap username"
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
    if users_exist(store).await? {
        return Ok(FirstAdmin::UsersExist);
    }
    let user = build().map_err(BootstrapError::Build)?;
    if user.username != username || user.role != Role::Administrator {
        return Err(BootstrapError::NotTheClaimedAdmin {
            username: username.to_owned(),
        });
    }

    let claimed = claim(store, username).await?;
    if claimed != username {
        // A start configured differently owns the bootstrap. If it has
        // finished, the store has its admin and this start has nothing to do.
        if users_exist(store).await? {
            return Ok(FirstAdmin::UsersExist);
        }
        return Err(BootstrapError::ClaimedForOther {
            claimed,
            configured: username.to_owned(),
        });
    }

    match store
        .create(&TypeName::from(USER_TYPE), new_user_fields(user))
        .await
    {
        Ok(id) => Ok(FirstAdmin::Created(id)),
        // The username or email is taken: that row is a user, so the store
        // has users now (a concurrent start with the same claim created it).
        Err(CoreError::UniqueViolation { .. }) => Ok(FirstAdmin::UsersExist),
        Err(e) => Err(e.into()),
    }
}

/// Whether the store holds any `User` row. A full scan rather than a filter:
/// a filter on a field would miss a row that lacks it, and this runs only at
/// startup while the bootstrap secrets are set.
pub async fn users_exist(store: &dyn RhypeStore) -> Result<bool, CoreError> {
    Ok(!store.scan(&TypeName::from(USER_TYPE)).await?.is_empty())
}

/// Take the bootstrap claim for `username`, or read who holds it. Returns the
/// claimed username: `username` itself when this call (or an earlier start
/// with the same configuration) holds the claim.
async fn claim(store: &dyn RhypeStore, username: &str) -> Result<String, BootstrapError> {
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
            Ok(_) => return Ok(username.to_owned()),
            Err(CoreError::UniqueViolation { .. }) => {}
            Err(e) => return Err(e.into()),
        }
        if let Some(holder) = claim_holder(store).await? {
            return Ok(holder);
        }
        // The claim was deleted between our create and the read: try again.
    }
    Err(CoreError::Store(format!(
        "the {BOOTSTRAP_CLAIM_KEY} setting kept disappearing while it was being claimed"
    ))
    .into())
}

/// The username the bootstrap claim names, or `None` when there is no claim.
pub async fn claim_holder(store: &dyn RhypeStore) -> Result<Option<String>, BootstrapError> {
    let rows = store
        .filter(FilterSpec {
            type_name: TypeName::from(SETTING_TYPE),
            field: "key".to_owned(),
            op: Compare::Eq,
            value: Value::String(BOOTSTRAP_CLAIM_KEY.to_owned()),
            limit: Some(1),
        })
        .await?;
    let Some(row) = rows.into_iter().next() else {
        return Ok(None);
    };
    let raw = match row.get("value") {
        Some(Value::String(raw)) => raw.clone(),
        other => return Err(BootstrapError::ClaimUnreadable(format!("{other:?}"))),
    };
    match serde_json::from_str::<String>(&raw) {
        Ok(name) => Ok(Some(name)),
        Err(_) => Err(BootstrapError::ClaimUnreadable(raw)),
    }
}
