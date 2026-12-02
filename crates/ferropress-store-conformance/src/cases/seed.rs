//! Once-per-site provisioning of the default taxonomies
//! (`ferropress_core::seed::provision_defaults`): seeded on a fresh store,
//! never again once the marker is written — so a deleted or re-keyed default
//! stays gone — and safe when two boots race.

use std::collections::BTreeMap;

use ferropress_core::seed::{
    DEFAULT_TAXONOMIES, Provisioned, SEED_MARKER_KEY, SeedOutcome, provision_defaults,
    seed_marker_present,
};
use ferropress_core::store::RhypeStore;
use ferropress_core::value::{TypeName, Value};
use ferropress_core::{SETTING_TYPE, TAXONOMY_TYPE};

use crate::{fields, s};

fn taxonomy() -> TypeName {
    TypeName::from(TAXONOMY_TYPE)
}

/// Every taxonomy row's key, with how many rows carry it.
async fn taxonomy_keys(store: &dyn RhypeStore) -> BTreeMap<String, usize> {
    let mut keys = BTreeMap::new();
    for row in store.scan(&taxonomy()).await.expect("scan taxonomies") {
        let Some(Value::String(key)) = row.get("key") else {
            panic!("taxonomy row {:?} has no string key", row.id);
        };
        *keys.entry(key.clone()).or_insert(0) += 1;
    }
    keys
}

/// The keys of [`DEFAULT_TAXONOMIES`], one row each.
fn default_keys() -> BTreeMap<String, usize> {
    DEFAULT_TAXONOMIES
        .iter()
        .map(|(key, _, _)| ((*key).to_owned(), 1))
        .collect()
}

/// How many `Setting` rows carry the seed marker's key.
async fn marker_rows(store: &dyn RhypeStore) -> usize {
    store
        .scan(&TypeName::from(SETTING_TYPE))
        .await
        .expect("scan settings")
        .iter()
        .filter(|row| row.get("key") == Some(&s(SEED_MARKER_KEY)))
        .count()
}

/// The id of the taxonomy row keyed `key`.
async fn taxonomy_id(store: &dyn RhypeStore, key: &str) -> ferropress_core::value::ObjectId {
    store
        .scan(&taxonomy())
        .await
        .expect("scan taxonomies")
        .into_iter()
        .find(|row| row.get("key") == Some(&s(key)))
        .unwrap_or_else(|| panic!("no taxonomy keyed {key:?}"))
        .id
}

/// A fresh store gets every default plus the marker; the next start is a
/// no-op, and leaves exactly one copy of each.
pub async fn fresh_store_is_seeded_once(store: &dyn RhypeStore) {
    assert!(!seed_marker_present(store).await.expect("marker lookup"));
    let first = provision_defaults(store).await.expect("first provision");
    let created: Vec<_> = DEFAULT_TAXONOMIES
        .iter()
        .map(|(key, _, _)| (*key, SeedOutcome::Created))
        .collect();
    assert_eq!(first, Provisioned::Seeded(created));
    assert!(seed_marker_present(store).await.expect("marker lookup"));

    let second = provision_defaults(store).await.expect("second provision");
    assert_eq!(second, Provisioned::AlreadySeeded);
    assert_eq!(taxonomy_keys(store).await, default_keys());
    assert_eq!(marker_rows(store).await, 1);

    // The seeded rows carry the WP-default shape the admin and themes rely on.
    let category = store
        .get(&taxonomy(), taxonomy_id(store, "category").await)
        .await
        .expect("get category");
    assert_eq!(category.get("label"), Some(&s("Categories")));
    assert_eq!(category.get("hierarchical"), Some(&Value::Bool(true)));
    assert_eq!(category.get("multiple"), Some(&Value::Bool(true)));
}

/// A default the owner deleted, or re-keyed, is not brought back by later
/// starts.
pub async fn deleted_or_rekeyed_default_stays_gone(store: &dyn RhypeStore) {
    provision_defaults(store).await.expect("first provision");

    let category = taxonomy_id(store, "category").await;
    store
        .delete(&taxonomy(), category)
        .await
        .expect("delete category");
    let tag = taxonomy_id(store, "tag").await;
    store
        .update(&taxonomy(), tag, fields([("key", s("topic"))]))
        .await
        .expect("re-key tag");

    for _ in 0..2 {
        let again = provision_defaults(store).await.expect("restart");
        assert_eq!(again, Provisioned::AlreadySeeded);
    }
    let want: BTreeMap<String, usize> = [("topic".to_owned(), 1)].into();
    assert_eq!(taxonomy_keys(store).await, want);
}

/// A store whose defaults exist but carry no marker (seeded by an older
/// release, or a boot that died between the two writes) is completed: the
/// defaults are reported present, none is duplicated, and the marker lands.
pub async fn unmarked_seed_is_completed(store: &dyn RhypeStore) {
    let (key, label, hierarchical) = DEFAULT_TAXONOMIES[0];
    store
        .create(
            &taxonomy(),
            fields([
                ("key", s(key)),
                ("label", s(label)),
                ("hierarchical", Value::Bool(hierarchical)),
                ("multiple", Value::Bool(true)),
                ("meta", Value::Json(serde_json::json!({}))),
            ]),
        )
        .await
        .expect("pre-existing default");

    let run = provision_defaults(store).await.expect("provision");
    let mut want = vec![(key, SeedOutcome::AlreadyPresent)];
    want.extend(
        DEFAULT_TAXONOMIES[1..]
            .iter()
            .map(|(k, _, _)| (*k, SeedOutcome::Created)),
    );
    assert_eq!(run, Provisioned::Seeded(want));
    assert_eq!(taxonomy_keys(store).await, default_keys());
    assert_eq!(marker_rows(store).await, 1);
}

/// Two boots provisioning the same fresh store at once both succeed and leave
/// exactly one copy of each default and of the marker. `a` and `b` are two
/// handles on ONE database: separate connections where the adapter allows it
/// (the remote store), else the same handle twice.
pub async fn concurrent_first_boots_seed_once(a: &dyn RhypeStore, b: &dyn RhypeStore) {
    let (first, second) = tokio::join!(provision_defaults(a), provision_defaults(b));
    first.expect("first boot");
    second.expect("second boot");
    assert_eq!(taxonomy_keys(a).await, default_keys());
    assert_eq!(marker_rows(a).await, 1);
    assert_eq!(
        provision_defaults(b).await.expect("third boot"),
        Provisioned::AlreadySeeded
    );
}
