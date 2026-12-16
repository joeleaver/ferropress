//! The typography default (`ferropress_core::typography::curl_for_wordpress_import`): a
//! site with a WordPress import record and no stored setting gets `true` stored, once; any
//! stored value, `false` included, is left alone; a site with no WordPress import is left
//! unset.

use ferropress_core::query::{Compare, FilterSpec};
use ferropress_core::store::RhypeStore;
use ferropress_core::typography::{Defaulted, TEXTURIZE_SETTING_KEY, curl_for_wordpress_import};
use ferropress_core::value::{TypeName, Value};
use ferropress_core::{IMPORT_RECORD_TYPE, SETTING_TYPE};

use crate::{fields, s};

/// Write an import record of `source`.
async fn record(store: &dyn RhypeStore, source: &str, id: &str) {
    let f = fields([
        ("key", s(&format!("{source}:post:{id}"))),
        ("source", s(source)),
        ("kind", s("post")),
        ("target_type", s("Post")),
        ("target_id", Value::U64(1)),
        ("fingerprint", s("f")),
        ("stamp", s("s")),
        ("adopted", Value::Bool(false)),
        ("imported_at", Value::DateTime(0)),
    ]);
    store
        .create(&TypeName::from(IMPORT_RECORD_TYPE), f)
        .await
        .expect("create import record");
}

/// The stored value of the setting, if any.
async fn stored(store: &dyn RhypeStore) -> Option<String> {
    let rows = store
        .filter(FilterSpec {
            type_name: TypeName::from(SETTING_TYPE),
            field: "key".to_owned(),
            op: Compare::Eq,
            value: s(TEXTURIZE_SETTING_KEY),
            limit: None,
        })
        .await
        .expect("filter settings");
    assert!(rows.len() <= 1, "one row per key");
    rows.first().and_then(|row| match row.get("value") {
        Some(Value::String(v)) => Some(v.clone()),
        _ => None,
    })
}

pub async fn wordpress_import_turns_curling_on_once(store: &dyn RhypeStore) {
    record(store, "other:example.com", "1").await;
    record(store, "wp:example.com", "2").await;
    let first = curl_for_wordpress_import(store).await.expect("first call");
    assert_eq!(first, Defaulted::TurnedOn);
    assert_eq!(stored(store).await.as_deref(), Some("true"));
    let second = curl_for_wordpress_import(store).await.expect("second call");
    assert_eq!(second, Defaulted::AlreadySet);
    assert_eq!(stored(store).await.as_deref(), Some("true"));
}

pub async fn a_stored_typography_setting_is_left_alone(store: &dyn RhypeStore) {
    record(store, "wp:example.com", "1").await;
    let off = fields([
        ("key", s(TEXTURIZE_SETTING_KEY)),
        ("value", s("false")),
        ("autoload", Value::Bool(true)),
    ]);
    store
        .create(&TypeName::from(SETTING_TYPE), off)
        .await
        .expect("store the setting off");
    let outcome = curl_for_wordpress_import(store).await.expect("call");
    assert_eq!(outcome, Defaulted::AlreadySet);
    assert_eq!(stored(store).await.as_deref(), Some("false"));
}

pub async fn a_site_not_from_wordpress_stays_unset(store: &dyn RhypeStore) {
    let empty = curl_for_wordpress_import(store).await.expect("empty site");
    assert_eq!(empty, Defaulted::NotImported);
    record(store, "other:example.com", "1").await;
    let other = curl_for_wordpress_import(store)
        .await
        .expect("other source");
    assert_eq!(other, Defaulted::NotImported);
    assert_eq!(stored(store).await, None);
}
