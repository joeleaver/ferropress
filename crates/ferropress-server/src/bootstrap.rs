//! The bootstrap admin: the first administrator, created at `serve` startup
//! from two secrets, for installs where nothing but the server runs (a hosted
//! container with no shell to run `create-user` in).
//!
//! * [`BOOTSTRAP_USER_KEY`] and [`BOOTSTRAP_PASSWORD_KEY`] are read through the
//!   `SecretStore`, like `FERROPRESS_ADMIN_SECRET`: the process environment, or
//!   the `--env-file` dotenv. Both or neither: one without the other, or values
//!   the account rules refuse (a password under 8 characters, a username with
//!   a space), fail startup instead of being ignored.
//! * The account is checked, hashed and written exactly as `create-user` does
//!   it ([`ValidatedAccount`]), with the administrator role.
//! * It is created only when the store has no users, and never changes an
//!   existing user, so the secrets can stay set across restarts (a changed
//!   password is never reset) and can be removed after the first boot. A
//!   store whose users are all deleted later gets one again, under whatever
//!   username is then configured. Concurrent starts against one store create
//!   one account at most: see [`ferropress_core::bootstrap`].

use anyhow::{Context, Result};

use ferropress_core::bootstrap::{FirstAdmin, provision_first_admin};
use ferropress_core::ports::{SecretRef, SecretStore};
use ferropress_core::store::RhypeStore;

use crate::accounts::ValidatedAccount;

/// The `SecretStore` key naming the bootstrap admin's username.
pub const BOOTSTRAP_USER_KEY: &str = "FERROPRESS_BOOTSTRAP_ADMIN_USER";
/// The `SecretStore` key holding the bootstrap admin's password.
pub const BOOTSTRAP_PASSWORD_KEY: &str = "FERROPRESS_BOOTSTRAP_ADMIN_PASSWORD";

/// Read and check the bootstrap admin secrets: `None` when neither is set.
pub async fn bootstrap_admin_config(secrets: &dyn SecretStore) -> Result<Option<ValidatedAccount>> {
    let read = |key: &'static str| async move {
        secrets
            .try_get(&SecretRef(key.to_owned()))
            .await
            .with_context(|| format!("reading {key}"))
    };
    let user = read(BOOTSTRAP_USER_KEY).await?;
    let password = read(BOOTSTRAP_PASSWORD_KEY).await?;
    bootstrap_account(user.as_deref(), password.as_deref())
}

/// Check the two bootstrap values. A variable that is set counts as set even
/// when empty, so an empty password is refused rather than taken for "off".
pub fn bootstrap_account(
    user: Option<&str>,
    password: Option<&str>,
) -> Result<Option<ValidatedAccount>> {
    match (user, password) {
        (None, None) => Ok(None),
        (Some(_), None) => anyhow::bail!(
            "{BOOTSTRAP_USER_KEY} is set but {BOOTSTRAP_PASSWORD_KEY} is not: \
             set both to create the first administrator, or neither"
        ),
        (None, Some(_)) => anyhow::bail!(
            "{BOOTSTRAP_PASSWORD_KEY} is set but {BOOTSTRAP_USER_KEY} is not: \
             set both to create the first administrator, or neither"
        ),
        (Some(user), Some(password)) => {
            ValidatedAccount::new(user, password, "administrator", None, None)
                .map(Some)
                .with_context(|| {
                    format!(
                        "invalid bootstrap admin ({BOOTSTRAP_USER_KEY} / {BOOTSTRAP_PASSWORD_KEY})"
                    )
                })
        }
    }
}

/// Create `account` as the first administrator if the store has no users, and
/// log what happened (never the password).
pub async fn provision_bootstrap_admin(
    store: &dyn RhypeStore,
    account: ValidatedAccount,
) -> Result<FirstAdmin> {
    let username = account.username().to_owned();
    let outcome = provision_first_admin(store, &username, || {
        account.into_new_user().map_err(|e| format!("{e:#}"))
    })
    .await
    .context("provisioning the bootstrap admin")?;
    match outcome {
        FirstAdmin::Created(id) => tracing::info!(
            username = %username,
            id = id.0,
            "bootstrap admin created; {BOOTSTRAP_PASSWORD_KEY} can now be removed",
        ),
        FirstAdmin::UsersExist => {
            tracing::info!("bootstrap admin skipped: store already has users")
        }
    }
    Ok(outcome)
}

#[cfg(test)]
mod tests;
