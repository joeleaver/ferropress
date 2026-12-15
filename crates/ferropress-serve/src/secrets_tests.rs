//! The stored-secrets vault against an embedded store.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use ferropress_auth::{Sealer, SigningKey};
use ferropress_core::error::Result as CoreResult;
use ferropress_core::ports::{SecretRef, SecretStore};
use ferropress_core::store::RhypeStore;
use ferropress_core::stored_secrets::STORED_SECRET_TYPE;
use ferropress_core::value::{TypeName, Value};
use ferropress_store_embedded::EmbeddedStore;

use super::*;

/// An environment held in memory.
#[derive(Default)]
struct Env(Mutex<HashMap<String, String>>);

#[async_trait]
impl SecretStore for Env {
    async fn get(&self, key: &SecretRef) -> CoreResult<String> {
        self.try_get(key)
            .await?
            .ok_or_else(|| CoreError::Unavailable(format!("{} not set", key.0)))
    }

    async fn try_get(&self, key: &SecretRef) -> CoreResult<Option<String>> {
        Ok(self.0.lock().unwrap().get(&key.0).cloned())
    }
}

fn sealer(secret: &str) -> Sealer {
    Sealer::new(&SigningKey::derive_from_secret(secret))
}

fn vault(store: &Arc<dyn RhypeStore>, secret: &str, env: &Arc<Env>) -> SecretVault {
    SecretVault::new(Arc::clone(store), sealer(secret), env.clone())
}

fn fixture() -> (Arc<dyn RhypeStore>, Arc<Env>) {
    (
        Arc::new(EmbeddedStore::open_in_memory().expect("store")),
        Arc::new(Env::default()),
    )
}

#[tokio::test]
async fn a_secret_round_trips_and_its_status_is_all_a_reader_gets() {
    let (store, env) = fixture();
    let v = vault(&store, "server secret", &env);
    assert_eq!(
        v.plugin_secret_status("list-sync", "api_key")
            .await
            .unwrap(),
        SecretStatus::NotSet
    );
    assert_eq!(v.plugin_secret("list-sync", "api_key").await.unwrap(), None);

    v.set_plugin_secret("list-sync", "api_key", "sk_live_first", 1)
        .await
        .unwrap();
    v.set_plugin_secret("list-sync", "api_key", "sk_live_second", 2)
        .await
        .unwrap();
    assert_eq!(
        v.plugin_secret_status("list-sync", "api_key")
            .await
            .unwrap(),
        SecretStatus::Set
    );
    assert_eq!(
        v.plugin_secret("list-sync", "api_key")
            .await
            .unwrap()
            .as_deref(),
        Some("sk_live_second")
    );
    // Another plugin's slot is another secret.
    assert_eq!(v.plugin_secret("other", "api_key").await.unwrap(), None);
}

#[tokio::test]
async fn the_store_holds_only_ciphertext_and_no_setting_row() {
    let (store, env) = fixture();
    let v = vault(&store, "server secret", &env);
    v.set_plugin_secret("list-sync", "api_key", "sk_live_plaintext", 1)
        .await
        .unwrap();
    let rows = store
        .scan(&TypeName::from(STORED_SECRET_TYPE))
        .await
        .unwrap();
    assert_eq!(rows.len(), 1, "replacing keeps one row per slot");
    let row = format!("{:?}", rows[0]);
    assert!(!row.contains("sk_live_plaintext"), "{row}");
    assert!(matches!(rows[0].get("sealed"), Some(Value::String(s)) if s.starts_with("fps1.")));
    // Nothing reaches the Setting table, which settings screens and the plugin settings
    // reader scan.
    let settings = store
        .scan(&TypeName::from(ferropress_core::SETTING_TYPE))
        .await
        .unwrap();
    assert!(
        !format!("{settings:?}").contains("list-sync"),
        "{settings:?}"
    );
}

#[tokio::test]
async fn a_changed_server_secret_needs_reentry_and_reads_as_absent() {
    let (store, env) = fixture();
    vault(&store, "old secret", &env)
        .set_plugin_secret("list-sync", "api_key", "sk_live_123", 1)
        .await
        .unwrap();
    let rotated = vault(&store, "new secret", &env);
    assert_eq!(
        rotated
            .plugin_secret_status("list-sync", "api_key")
            .await
            .unwrap(),
        SecretStatus::NeedsReentry
    );
    assert_eq!(
        rotated.plugin_secret("list-sync", "api_key").await.unwrap(),
        None
    );
    // Entering it again under the new key makes it readable.
    rotated
        .set_plugin_secret("list-sync", "api_key", "sk_live_456", 2)
        .await
        .unwrap();
    assert_eq!(
        rotated
            .plugin_secret("list-sync", "api_key")
            .await
            .unwrap()
            .as_deref(),
        Some("sk_live_456")
    );
}

#[tokio::test]
async fn a_value_moved_to_another_slot_does_not_open() {
    let (store, env) = fixture();
    let v = vault(&store, "server secret", &env);
    v.set_plugin_secret("victim", "api_key", "sk_victim", 1)
        .await
        .unwrap();
    v.set_plugin_secret("thief", "api_key", "sk_thief", 1)
        .await
        .unwrap();
    // Copy the victim's sealed value into the thief's row.
    let rows = store
        .scan(&TypeName::from(STORED_SECRET_TYPE))
        .await
        .unwrap();
    let sealed_of = |slot: &str| {
        rows.iter()
            .find(|r| r.get("slot") == Some(&Value::String(slot.to_owned())))
            .unwrap()
    };
    let victim = sealed_of("plugin:victim:api_key")
        .get("sealed")
        .cloned()
        .unwrap();
    let thief = sealed_of("plugin:thief:api_key").id;
    store
        .update(
            &TypeName::from(STORED_SECRET_TYPE),
            thief,
            ferropress_core::value::FieldMap::from([("sealed".to_owned(), victim)]),
        )
        .await
        .unwrap();
    assert_eq!(v.plugin_secret("thief", "api_key").await.unwrap(), None);
    assert_eq!(
        v.plugin_secret_status("thief", "api_key").await.unwrap(),
        SecretStatus::NeedsReentry
    );
}

#[tokio::test]
async fn the_environment_overrides_a_stored_value() {
    let (store, env) = fixture();
    let v = vault(&store, "server secret", &env);
    v.set_plugin_secret("list-sync", "api_key", "stored", 1)
        .await
        .unwrap();
    env.0.lock().unwrap().insert(
        "FERROPRESS_PLUGIN_LIST_SYNC__API_KEY".to_owned(),
        "from-env".to_owned(),
    );
    assert_eq!(
        v.plugin_secret_status("list-sync", "api_key")
            .await
            .unwrap(),
        SecretStatus::FromEnvironment
    );
    assert_eq!(
        v.plugin_secret("list-sync", "api_key")
            .await
            .unwrap()
            .as_deref(),
        Some("from-env")
    );
}

#[tokio::test]
async fn a_plugin_cant_reach_another_plugins_environment_value() {
    let (store, env) = fixture();
    let v = vault(&store, "server secret", &env);
    env.0.lock().unwrap().insert(
        "FERROPRESS_PLUGIN_LIST_SYNC__API_KEY".to_owned(),
        "list-sync's key".to_owned(),
    );
    // Every other spelling that once named the same variable reads nothing.
    for (plugin, key) in [
        ("list", "sync_api_key"),
        ("list_sync", "api_key"),
        ("list-sync", "api-key"),
        ("list", "sync__api_key"),
    ] {
        assert_eq!(
            v.plugin_secret(plugin, key).await.unwrap(),
            None,
            "{plugin} {key}"
        );
        assert_eq!(
            v.plugin_secret_status(plugin, key).await.unwrap(),
            SecretStatus::NotSet
        );
    }
}

#[tokio::test]
async fn clearing_forgets_the_stored_value() {
    let (store, env) = fixture();
    let v = vault(&store, "server secret", &env);
    assert!(!v.clear_plugin_secret("list-sync", "api_key").await.unwrap());
    v.set_plugin_secret("list-sync", "api_key", "x", 1)
        .await
        .unwrap();
    assert!(v.clear_plugin_secret("list-sync", "api_key").await.unwrap());
    assert_eq!(
        v.plugin_secret_status("list-sync", "api_key")
            .await
            .unwrap(),
        SecretStatus::NotSet
    );
}

#[tokio::test]
async fn bad_names_and_values_are_refused() {
    let (store, env) = fixture();
    let v = vault(&store, "server secret", &env);
    for (plugin, key, value) in [
        ("Bad Id", "k", "v"),
        ("ok", "", "v"),
        ("ok", "a.b", "v"),
        ("ok", "k", ""),
    ] {
        assert!(
            matches!(
                v.set_plugin_secret(plugin, key, value, 1).await,
                Err(SecretError::Invalid(_))
            ),
            "{plugin:?} {key:?} {value:?}"
        );
    }
    let long = "x".repeat(SECRET_MAX_BYTES + 1);
    assert!(matches!(
        v.set_plugin_secret("ok", "k", &long, 1).await,
        Err(SecretError::Invalid(_))
    ));
}
