//! The stored-secrets vault (`docs/design/forms.md`, 4.6, decision D5): secrets an owner
//! enters in the admin or over MCP, kept encrypted and write-only.
//!
//! - **Encrypted.** Each value is sealed ([`ferropress_auth::sealed`]) under a key derived
//!   from the server secret, bound to its slot, and stored as a
//!   [`STORED_SECRET_TYPE`] row: a database dump alone doesn't reveal it. The vault exists
//!   only where the server secret does ([`SecretVault::new`] takes the [`Sealer`]), so
//!   without one nothing can be stored or read.
//! - **Write-only.** What the admin and MCP read is a [`SecretStatus`]: set, not set,
//!   set by the environment, or needs re-entry. The one call that answers the value,
//!   [`SecretVault::plugin_secret`], is for the plugin host's `fp_get_secret`, which hands
//!   a plugin its own secrets and nobody else's.
//! - **The environment wins.** `FERROPRESS_PLUGIN_<ID>__<KEY>`
//!   ([`plugin_secret_env`]), read through the [`SecretStore`] port, overrides a stored
//!   value, for operators who keep secrets out of the database.
//! - **A changed server secret.** Stored values sealed under the old one no longer open:
//!   their status is [`SecretStatus::NeedsReentry`] and the plugin sees them as absent
//!   until the owner enters them again.

use std::sync::Arc;

use ferropress_auth::{OpenError, SealedSecret, Sealer};
use ferropress_core::error::CoreError;
use ferropress_core::ports::{SecretRef, SecretStore};
use ferropress_core::query::{Compare, FilterSpec};
use ferropress_core::store::RhypeStore;
use ferropress_core::stored_secrets::{
    SECRET_MAX_BYTES, STORED_SECRET_TYPE, plugin_secret_env, plugin_secret_slot,
};
use ferropress_core::txn::{Conflict, Transaction};
use ferropress_core::value::{FieldMap, Object, TypeName, Value};

/// What the admin and MCP may know about a secret.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SecretStatus {
    /// Nothing stored and no environment override.
    NotSet,
    /// A stored value that opens with this server's key.
    Set,
    /// The environment variable overrides whatever is stored.
    FromEnvironment,
    /// A stored value that no longer opens (the server secret changed): enter it again.
    NeedsReentry,
}

/// Why a vault call was refused.
#[derive(Debug, thiserror::Error)]
pub enum SecretError {
    /// The plugin id, key or value breaks a rule (the message says which).
    #[error("{0}")]
    Invalid(String),
    /// The store failed.
    #[error(transparent)]
    Store(#[from] CoreError),
}

type Result<T> = std::result::Result<T, SecretError>;

/// How many times a write retries after losing a race on the slot.
const WRITE_ATTEMPTS: usize = 5;

/// Stored secrets: sealed in the store, overridden by the environment.
#[derive(Clone)]
pub struct SecretVault {
    store: Arc<dyn RhypeStore>,
    sealer: Sealer,
    env: Arc<dyn SecretStore>,
}

impl SecretVault {
    /// The vault over `store`, sealing with `sealer` (derived from the server secret) and
    /// reading overrides from `env`.
    pub fn new(store: Arc<dyn RhypeStore>, sealer: Sealer, env: Arc<dyn SecretStore>) -> Self {
        Self { store, sealer, env }
    }

    /// The sealer, for secrets kept elsewhere under the same key (a webhook's, inside
    /// `Form.actions`).
    pub fn sealer(&self) -> &Sealer {
        &self.sealer
    }

    /// Store `value` as plugin `plugin`'s secret setting `key`, replacing any stored one.
    pub async fn set_plugin_secret(
        &self,
        plugin: &str,
        key: &str,
        value: &str,
        now: i64,
    ) -> Result<()> {
        check_name(plugin, key)?;
        if value.is_empty() {
            return Err(SecretError::Invalid(
                "a secret can't be empty; clear it instead".to_owned(),
            ));
        }
        if value.len() > SECRET_MAX_BYTES {
            return Err(SecretError::Invalid(format!(
                "a secret is at most {SECRET_MAX_BYTES} bytes"
            )));
        }
        let slot = plugin_secret_slot(plugin, key);
        let sealed = self.sealer.seal(&slot, value.as_bytes());
        let fields = FieldMap::from([
            (
                "sealed".to_owned(),
                Value::String(sealed.as_str().to_owned()),
            ),
            ("updated_at".to_owned(), Value::DateTime(now)),
        ]);
        for _ in 0..WRITE_ATTEMPTS {
            let mut txn = Transaction::new();
            match self.row(&slot).await? {
                Some(row) => {
                    txn.update(STORED_SECRET_TYPE, row.id, fields.clone());
                }
                None => {
                    let mut create = fields.clone();
                    create.insert("slot".to_owned(), Value::String(slot.clone()));
                    txn.create(STORED_SECRET_TYPE, create);
                }
            }
            match self.store.transaction(txn).await {
                Ok(_) => return Ok(()),
                // Another writer created or deleted the slot meanwhile: decide again.
                Err(CoreError::Conflict(Conflict::Unique { .. }) | CoreError::NotFound { .. }) => {
                    continue;
                }
                Err(e) => return Err(e.into()),
            }
        }
        Err(SecretError::Store(CoreError::Unavailable(format!(
            "the secret {slot} kept changing while it was saved; try again"
        ))))
    }

    /// Forget plugin `plugin`'s stored secret `key`. Answers whether one was stored. The
    /// environment override, if any, still applies.
    pub async fn clear_plugin_secret(&self, plugin: &str, key: &str) -> Result<bool> {
        check_name(plugin, key)?;
        let Some(row) = self.row(&plugin_secret_slot(plugin, key)).await? else {
            return Ok(false);
        };
        match self
            .store
            .delete(&TypeName::from(STORED_SECRET_TYPE), row.id)
            .await
        {
            Ok(()) | Err(CoreError::NotFound { .. }) => Ok(true),
            Err(e) => Err(e.into()),
        }
    }

    /// What the admin may know about plugin `plugin`'s secret `key`.
    pub async fn plugin_secret_status(&self, plugin: &str, key: &str) -> Result<SecretStatus> {
        check_name(plugin, key)?;
        if self.env_value(plugin, key).await?.is_some() {
            return Ok(SecretStatus::FromEnvironment);
        }
        Ok(match self.stored(plugin, key).await? {
            Stored::None => SecretStatus::NotSet,
            Stored::Opens(_) => SecretStatus::Set,
            Stored::DoesNotOpen => SecretStatus::NeedsReentry,
        })
    }

    /// Plugin `plugin`'s secret `key`: the environment's, else the stored one if it opens.
    /// Only for the plugin host's `fp_get_secret`, which calls it for the calling plugin's
    /// own id: no admin or MCP read answers a value.
    pub async fn plugin_secret(&self, plugin: &str, key: &str) -> Result<Option<String>> {
        check_name(plugin, key)?;
        if let Some(value) = self.env_value(plugin, key).await? {
            return Ok(Some(value));
        }
        Ok(match self.stored(plugin, key).await? {
            Stored::Opens(value) => Some(value),
            Stored::None | Stored::DoesNotOpen => None,
        })
    }

    async fn env_value(&self, plugin: &str, key: &str) -> Result<Option<String>> {
        let Some(name) = plugin_secret_env(plugin, key) else {
            return Ok(None);
        };
        Ok(self
            .env
            .try_get(&SecretRef(name))
            .await?
            .filter(|v| !v.is_empty()))
    }

    async fn stored(&self, plugin: &str, key: &str) -> Result<Stored> {
        let slot = plugin_secret_slot(plugin, key);
        let Some(row) = self.row(&slot).await? else {
            return Ok(Stored::None);
        };
        let Some(Value::String(sealed)) = row.get("sealed") else {
            return Ok(Stored::DoesNotOpen);
        };
        let sealed = SealedSecret::from_stored(sealed.clone());
        Ok(match self.sealer.open(&slot, &sealed) {
            Ok(bytes) => match String::from_utf8(bytes) {
                Ok(value) => Stored::Opens(value),
                Err(_) => Stored::DoesNotOpen,
            },
            Err(OpenError::Malformed | OpenError::DoesNotOpen) => Stored::DoesNotOpen,
        })
    }

    async fn row(&self, slot: &str) -> Result<Option<Object>> {
        Ok(self
            .store
            .filter(FilterSpec {
                type_name: TypeName::from(STORED_SECRET_TYPE),
                field: "slot".to_owned(),
                op: Compare::Eq,
                value: Value::String(slot.to_owned()),
                limit: Some(1),
            })
            .await?
            .into_iter()
            .next())
    }
}

enum Stored {
    None,
    Opens(String),
    DoesNotOpen,
}

fn check_name(plugin: &str, key: &str) -> Result<()> {
    if !ferropress_core::entity::is_valid_plugin_id(plugin) {
        return Err(SecretError::Invalid(format!(
            "{plugin:?} is not a plugin id"
        )));
    }
    let key_ok = !key.is_empty()
        && key.len() <= 100
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
    if !key_ok {
        return Err(SecretError::Invalid(format!(
            "{key:?} is not a setting key (letters, digits, `_` and `-`, at most 100)"
        )));
    }
    Ok(())
}

#[cfg(test)]
#[path = "secrets_tests.rs"]
mod tests;
