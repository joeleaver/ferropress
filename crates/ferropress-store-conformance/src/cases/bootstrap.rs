//! Provisioning the first administrator from deployment configuration
//! (`ferropress_core::bootstrap::provision_first_admin`): created only on a
//! store with no users, never touching an existing one, finished after an
//! interrupted start, and exactly one account however many starts race.

use ferropress_core::USER_TYPE;
use ferropress_core::bootstrap::{
    BOOTSTRAP_CLAIM_KEY, BootstrapError, FirstAdmin, claim_holder, provision_first_admin,
};
use ferropress_core::role::Role;
use ferropress_core::store::RhypeStore;
use ferropress_core::users::{NewUser, new_user_fields};
use ferropress_core::value::{Object, TypeName, Value};

use crate::{fields, s};

/// A stand-in password hash: the store keeps it verbatim, and this suite
/// checks the store, not Argon2.
const HASH: &str = "$argon2id$v=19$m=19456,t=2,p=1$conformance$fixture";

fn user_type() -> TypeName {
    TypeName::from(USER_TYPE)
}

/// The account a start configured with `username` provisions.
fn admin(username: &str) -> NewUser {
    NewUser {
        username: username.to_owned(),
        display_name: username.to_owned(),
        email: format!("{username}@localhost"),
        role: Role::Administrator,
        password_hash: HASH.to_owned(),
    }
}

/// Provision `username`'s admin.
async fn provision(store: &dyn RhypeStore, username: &str) -> Result<FirstAdmin, BootstrapError> {
    provision_first_admin(store, username, || Ok(admin(username))).await
}

/// Every user row.
async fn users(store: &dyn RhypeStore) -> Vec<Object> {
    store.scan(&user_type()).await.expect("scan users")
}

/// Write the bootstrap claim for `username` directly, as a start that stopped
/// right after claiming would have left it.
async fn write_claim(store: &dyn RhypeStore, username: &str) {
    store
        .create(
            &TypeName::from(ferropress_core::SETTING_TYPE),
            fields([
                ("key", s(BOOTSTRAP_CLAIM_KEY)),
                ("value", s(&serde_json::to_string(username).expect("json"))),
                ("autoload", Value::Bool(false)),
            ]),
        )
        .await
        .expect("write the claim");
}

/// A fresh store gets the administrator and the claim; the next start finds
/// users and does not even build the account.
pub async fn fresh_store_gets_one_admin(store: &dyn RhypeStore) {
    let FirstAdmin::Created(id) = provision(store, "root").await.expect("first start") else {
        panic!("a fresh store must get its admin");
    };
    let row = store.get(&user_type(), id).await.expect("get the admin");
    assert_eq!(row.get("slug"), Some(&s("root")));
    assert_eq!(row.get("role"), Some(&s("administrator")));
    assert_eq!(row.get("password_hash"), Some(&s(HASH)));
    assert_eq!(
        claim_holder(store).await.expect("claim"),
        Some("root".to_owned())
    );

    let again = provision_first_admin(store, "root", || -> Result<NewUser, String> {
        panic!("a store with users must not build the account")
    })
    .await
    .expect("second start");
    assert_eq!(again, FirstAdmin::UsersExist);
    assert_eq!(users(store).await.len(), 1);
}

/// A store whose only user is not an administrator is left exactly as it is:
/// no admin, no claim, the user unchanged.
pub async fn existing_user_is_left_alone(store: &dyn RhypeStore) {
    let mut reader = admin("reader");
    reader.role = Role::Subscriber;
    reader.password_hash = "kept".to_owned();
    let id = store
        .create(&user_type(), new_user_fields(reader))
        .await
        .expect("seed a subscriber");
    let before = store.get(&user_type(), id).await.expect("get");

    assert_eq!(
        provision(store, "root").await.expect("start"),
        FirstAdmin::UsersExist
    );
    let after = users(store).await;
    assert_eq!(after.len(), 1);
    assert_eq!(after[0], before);
    assert_eq!(claim_holder(store).await.expect("claim"), None);
}

/// A start that claimed and then stopped before creating the user is finished
/// by the next start with the same configuration.
pub async fn interrupted_bootstrap_is_finished(store: &dyn RhypeStore) {
    write_claim(store, "root").await;
    assert!(matches!(
        provision(store, "root").await.expect("restart"),
        FirstAdmin::Created(_)
    ));
    let rows = users(store).await;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].get("slug"), Some(&s("root")));
}

/// A claim for another username, with no user yet, makes this start create
/// nothing and say why.
pub async fn claim_for_another_username_creates_nothing(store: &dyn RhypeStore) {
    write_claim(store, "alice").await;
    match provision(store, "bob").await {
        Err(BootstrapError::ClaimedForOther {
            claimed,
            configured,
        }) => {
            assert_eq!((claimed.as_str(), configured.as_str()), ("alice", "bob"));
        }
        other => panic!("expected ClaimedForOther, got {other:?}"),
    }
    assert!(users(store).await.is_empty());
}

/// Starts racing on one fresh store, through two handles on it (separate
/// connections where the adapter allows it, else the same handle twice):
/// with one configuration exactly one creates the admin; with two
/// configurations still exactly one account lands, and every other start
/// either finds users or is told the claim is another's.
pub async fn concurrent_starts_create_one_admin(a: &dyn RhypeStore, b: &dyn RhypeStore) {
    let same = futures_util::future::join_all(
        (0..8).map(|i| provision(if i % 2 == 0 { a } else { b }, "root")),
    )
    .await;
    let created = same
        .iter()
        .filter(|r| matches!(r, Ok(FirstAdmin::Created(_))))
        .count();
    assert_eq!(created, 1, "{same:?}");
    assert!(
        same.iter()
            .all(|r| matches!(r, Ok(FirstAdmin::Created(_) | FirstAdmin::UsersExist))),
        "{same:?}"
    );
    assert_eq!(users(a).await.len(), 1);
}

/// Like [`concurrent_starts_create_one_admin`], but the racing starts are
/// configured with different usernames: still exactly one account.
pub async fn differently_configured_starts_create_one_admin(
    a: &dyn RhypeStore,
    b: &dyn RhypeStore,
) {
    let names = ["alice", "bob", "carol", "dave"];
    let results = futures_util::future::join_all(
        names
            .iter()
            .enumerate()
            .map(|(i, name)| provision(if i % 2 == 0 { a } else { b }, name)),
    )
    .await;
    let created: Vec<_> = results
        .iter()
        .filter_map(|r| match r {
            Ok(FirstAdmin::Created(id)) => Some(*id),
            _ => None,
        })
        .collect();
    assert_eq!(created.len(), 1, "{results:?}");
    assert!(
        results.iter().all(|r| matches!(
            r,
            Ok(FirstAdmin::Created(_) | FirstAdmin::UsersExist)
                | Err(BootstrapError::ClaimedForOther { .. })
        )),
        "{results:?}"
    );
    let rows = users(a).await;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].id, created[0]);
    // The one account is the claim holder's.
    let holder = claim_holder(a).await.expect("claim").expect("claimed");
    assert_eq!(rows[0].get("slug"), Some(&s(&holder)));
}
