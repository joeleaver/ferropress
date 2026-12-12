//! The settings save's retry loop (`crate::admin::settings::service`), raced for real: a
//! store that runs another writer's write just before the save's first commit, so that
//! write lands between the save's reads and its commit, the window the save's guards exist
//! for. The save loses, reads again, and decides again from what is there now: it refuses a
//! theme deleted meanwhile, and it lands over a row another save created first.

use std::sync::atomic::Ordering;

use serde_json::json;

use ferropress_render_form::DEFAULT_THEME;
use ferropress_serve::themes::live::LiveThemes;
use ferropress_serve::themes::stored::StoredThemes;

use super::harness::send;
use super::racing_store::{Interloper, RacingStore, Trigger};
use super::themes_api::Site;
use super::*;

/// Route `site`'s requests through a [`RacingStore`] running `interloper`.
fn race(site: &mut Site, interloper: Interloper) -> Arc<RacingStore> {
    let racing = Arc::new(RacingStore::new(
        site.store.clone(),
        Trigger::Transaction,
        interloper,
    ));
    site.state.store = racing.clone();
    racing
}

/// Fork the built-in as `press` and serve it on this instance, so the settings offer it.
async fn fork_press(site: &Site) {
    let (status, body) = site
        .call(
            "POST",
            &format!("/admin/api/themes/{DEFAULT_THEME}/fork"),
            Some(json!({"new_id": "press", "name": "Press"})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let stored = StoredThemes::new(site.state.store.clone(), site.state.blobs.clone());
    LiveThemes::new(stored, site.state.theme.clone())
        .refresh("press")
        .await
        .expect("serve the fork");
}

/// Save `values` as the site's settings.
async fn put(site: &Site, values: serde_json::Value) -> (StatusCode, serde_json::Value) {
    site.call(
        "PUT",
        "/admin/api/settings",
        Some(json!({ "values": values })),
    )
    .await
}

/// A save making a fork the site's theme, with the fork deleted (on another instance)
/// between the save's reads and its commit: the save's guard fails, it reads again, sees the
/// theme is deleted, and refuses it. Nothing of the save is written.
#[tokio::test]
async fn a_save_retried_after_its_theme_was_deleted_refuses_it() {
    let dir = tempfile::tempdir().unwrap();
    let mut site = Site::boot(dir.path()).await;
    fork_press(&site).await;
    let (_, before) = site.call("GET", "/admin/api/settings", None).await;

    // Another instance: the same store, without the racing one in front of it.
    let other = site.state.clone();
    let cookie = site.cookie.clone();
    let racing = race(
        &mut site,
        Box::new(move || {
            Box::pin(async move {
                let (status, body) =
                    send(&other, "DELETE", "/admin/api/themes/press", &cookie, None).await;
                assert_eq!(
                    status,
                    StatusCode::OK,
                    "the other instance deletes it: {body}"
                );
            })
        }),
    );
    let (status, body) = put(
        &site,
        json!({"appearance.theme": "press", "site.title": "Renamed"}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(body["field"], "appearance.theme", "{body}");
    assert!(
        body["error"].as_str().unwrap().contains("deleted"),
        "{body}"
    );
    assert_eq!(
        racing.transactions.load(Ordering::SeqCst),
        1,
        "the first attempt lost; the second was refused before committing"
    );
    let (_, after) = site.call("GET", "/admin/api/settings", None).await;
    assert_eq!(after["values"], before["values"], "nothing was written");
}

/// A save creating the site's first `appearance.theme` row, with another save creating it
/// first: the save's create loses on the unique key, it reads again, and lands as an update
/// of that row, in one more attempt.
#[tokio::test]
async fn a_save_retried_after_another_save_lands_over_it() {
    let dir = tempfile::tempdir().unwrap();
    let mut site = Site::boot(dir.path()).await;
    fork_press(&site).await;

    let store = site.store.clone();
    let racing = race(
        &mut site,
        Box::new(move || {
            Box::pin(async move {
                store
                    .create(
                        &TypeName::from(SETTING_TYPE),
                        FieldMap::from([
                            (
                                "key".to_owned(),
                                Value::String("appearance.theme".to_owned()),
                            ),
                            (
                                "value".to_owned(),
                                Value::String(format!("\"{DEFAULT_THEME}\"")),
                            ),
                            ("autoload".to_owned(), Value::Bool(true)),
                        ]),
                    )
                    .await
                    .expect("the other save creates the row");
            })
        }),
    );
    let (status, body) = put(&site, json!({"appearance.theme": "press"})).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["values"]["appearance.theme"], "press", "{body}");
    assert_eq!(racing.transactions.load(Ordering::SeqCst), 2);
    let rows: Vec<_> = site
        .store
        .scan(&TypeName::from(SETTING_TYPE))
        .await
        .unwrap()
        .into_iter()
        .filter(|row| row.get("key") == Some(&Value::String("appearance.theme".to_owned())))
        .collect();
    assert_eq!(rows.len(), 1, "one row, updated");
}
