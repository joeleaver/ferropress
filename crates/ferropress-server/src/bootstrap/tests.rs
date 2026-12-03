//! The bootstrap admin over a real (in-memory) embedded store: its config
//! rules, that the created account's password verifies, that a later start
//! changes nothing, and that racing starts create one account. The race
//! across both store adapters is in `ferropress-store-conformance`
//! (`cases::bootstrap`); logging in through the real binary is in
//! `tests/bootstrap_admin_e2e.rs`.

use std::collections::HashMap;
use std::sync::Arc;

use async_trait::async_trait;

use ferropress_auth::{hash_password, verify_password};
use ferropress_core::USER_TYPE;
use ferropress_core::error::{CoreError, Result as CoreResult};
use ferropress_core::session::set_password_hash;
use ferropress_core::users::new_user_fields;
use ferropress_core::value::{Object, TypeName, Value};
use ferropress_store_embedded::EmbeddedStore;

use super::*;

const USER: &str = "owner";
const PASSWORD: &str = "bootstrap-password";

/// A `SecretStore` over a fixed map, so the tests never touch the process env.
struct MapSecrets(HashMap<&'static str, &'static str>);

#[async_trait]
impl SecretStore for MapSecrets {
    async fn get(&self, key: &SecretRef) -> CoreResult<String> {
        self.try_get(key)
            .await?
            .ok_or_else(|| CoreError::Unavailable(format!("secret {} not set", key.0)))
    }

    async fn try_get(&self, key: &SecretRef) -> CoreResult<Option<String>> {
        Ok(self.0.get(key.0.as_str()).map(|v| (*v).to_owned()))
    }
}

fn secrets(pairs: &[(&'static str, &'static str)]) -> MapSecrets {
    MapSecrets(pairs.iter().copied().collect())
}

fn store() -> Arc<EmbeddedStore> {
    Arc::new(EmbeddedStore::open_in_memory().expect("in-memory store"))
}

fn account() -> ValidatedAccount {
    bootstrap_account(Some(USER), Some(PASSWORD))
        .expect("valid")
        .expect("configured")
}

async fn users(store: &EmbeddedStore) -> Vec<Object> {
    store
        .scan(&TypeName::from(USER_TYPE))
        .await
        .expect("scan users")
}

fn password_hash(row: &Object) -> &str {
    match row.get("password_hash") {
        Some(Value::String(hash)) => hash,
        other => panic!("no password hash: {other:?}"),
    }
}

#[tokio::test]
async fn neither_secret_means_no_bootstrap() {
    let config = bootstrap_admin_config(&secrets(&[])).await.expect("ok");
    assert!(config.is_none());
}

#[tokio::test]
async fn both_secrets_make_an_administrator_account() {
    let account = bootstrap_admin_config(&secrets(&[
        (BOOTSTRAP_USER_KEY, " owner "),
        (BOOTSTRAP_PASSWORD_KEY, PASSWORD),
    ]))
    .await
    .expect("ok")
    .expect("configured");
    assert_eq!(account.username(), USER);
    assert_eq!(account.role(), ferropress_core::Role::Administrator);
    assert!(
        !format!("{account:?}").contains(PASSWORD),
        "Debug must not print the password"
    );
}

#[tokio::test]
async fn a_half_set_config_is_an_error() {
    for (pairs, missing) in [
        (&[(BOOTSTRAP_USER_KEY, USER)][..], BOOTSTRAP_PASSWORD_KEY),
        (
            &[(BOOTSTRAP_PASSWORD_KEY, PASSWORD)][..],
            BOOTSTRAP_USER_KEY,
        ),
    ] {
        let err = bootstrap_admin_config(&secrets(pairs))
            .await
            .expect_err("half-set");
        assert!(
            err.to_string().contains(&format!("{missing} is not")),
            "{err}"
        );
    }
}

#[test]
fn an_empty_or_weak_password_or_bad_username_is_an_error() {
    for (user, password, field) in [
        (USER, "", "password"),
        (USER, "short", "password"),
        ("", PASSWORD, "username"),
        ("two words", PASSWORD, "username"),
    ] {
        let err = bootstrap_account(Some(user), Some(password)).expect_err("refused");
        let text = format!("{err:#}");
        assert!(text.contains(BOOTSTRAP_USER_KEY), "{text}");
        assert!(text.contains(field), "{text}");
        assert!(
            password.is_empty() || !text.contains(password),
            "never echo the password: {text}"
        );
    }
}

#[tokio::test]
async fn an_empty_store_gets_an_admin_whose_password_verifies() {
    let store = store();
    let outcome = provision_bootstrap_admin(store.as_ref(), account())
        .await
        .expect("provision");
    assert!(matches!(outcome, FirstAdmin::Created(_)), "{outcome:?}");
    let rows = users(&store).await;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].get("slug"), Some(&Value::String(USER.to_owned())));
    assert_eq!(
        rows[0].get("role"),
        Some(&Value::String("administrator".to_owned()))
    );
    assert!(verify_password(password_hash(&rows[0]), PASSWORD));
}

#[tokio::test]
async fn a_later_start_keeps_a_changed_password() {
    let store = store();
    provision_bootstrap_admin(store.as_ref(), account())
        .await
        .expect("first start");
    let id = users(&store).await[0].id;
    set_password_hash(
        store.as_ref(),
        id,
        hash_password("changed-afterwards").expect("hash"),
    )
    .await
    .expect("change the password");
    let changed = users(&store).await;

    let outcome = provision_bootstrap_admin(store.as_ref(), account())
        .await
        .expect("second start");
    assert_eq!(outcome, FirstAdmin::UsersExist);
    let after = users(&store).await;
    assert_eq!(after, changed, "the second start must write nothing");
    assert!(verify_password(
        password_hash(&after[0]),
        "changed-afterwards"
    ));
    assert!(!verify_password(password_hash(&after[0]), PASSWORD));
}

#[tokio::test]
async fn a_store_with_a_non_admin_user_is_left_alone() {
    let store = store();
    let reader = ValidatedAccount::new("reader", "reader-password", "subscriber", None, None)
        .expect("valid")
        .into_new_user()
        .expect("hash");
    store
        .create(&TypeName::from(USER_TYPE), new_user_fields(reader))
        .await
        .expect("seed a subscriber");
    let before = users(&store).await;

    let outcome = provision_bootstrap_admin(store.as_ref(), account())
        .await
        .expect("start");
    assert_eq!(outcome, FirstAdmin::UsersExist);
    assert_eq!(users(&store).await, before);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn racing_starts_create_exactly_one_admin() {
    let store = store();
    let starts: Vec<_> = (0..6)
        .map(|_| {
            let store = Arc::clone(&store);
            tokio::spawn(async move { provision_bootstrap_admin(store.as_ref(), account()).await })
        })
        .collect();
    let mut created = 0;
    for start in starts {
        match start.await.expect("join").expect("provision") {
            FirstAdmin::Created(_) => created += 1,
            FirstAdmin::UsersExist => {}
        }
    }
    assert_eq!(created, 1);
    let rows = users(&store).await;
    assert_eq!(rows.len(), 1);
    assert!(verify_password(password_hash(&rows[0]), PASSWORD));
}
