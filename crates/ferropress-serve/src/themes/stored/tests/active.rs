//! A delete racing a settings save that makes the same theme the site's
//! (`super::super::active`): whichever commits second loses its guard, so the site never
//! names a deleted theme, with the `appearance.theme` row absent (the site never saved its
//! theme) or present, the theme's activation token absent or present, and for a theme with
//! no stored lineage. A delete writes nothing to `appearance.theme`, is not stopped by a
//! corrupt one, and commits beside a save of another theme.

use std::sync::Arc;

use ferropress_core::SETTING_TYPE;
use ferropress_core::error::CoreError;
use ferropress_core::store::RhypeStore;
use ferropress_core::txn::{Conflict, Transaction};
use ferropress_core::value::{FieldMap, Object, ObjectId, TypeName, Value};
use ferropress_render_form::DEFAULT_THEME;

use super::super::{
    ACTIVE_THEME_KEY, ForkRequest, ForkSource, LocalThemes, StoredThemeError, StoredThemes,
};
use super::*;

/// Fork the built-in as `id`, a store-owned theme the site does not use.
async fn store_owned(h: &Harness, id: &str) {
    fork_through(h, &h.themes, id).await;
}

/// [`store_owned`] through `themes`.
async fn fork_through(h: &Harness, themes: &StoredThemes, id: &str) {
    themes
        .fork(
            &h.admin,
            ForkRequest {
                source: ForkSource::BuiltIn,
                new_id: id,
                name: id,
            },
            &LocalThemes::default(),
            &h.site,
        )
        .await
        .expect("fork");
}

/// The `appearance.theme` row, if there is one.
async fn setting_object(store: &Arc<dyn RhypeStore>) -> Option<Object> {
    store
        .scan(&TypeName::from(SETTING_TYPE))
        .await
        .unwrap()
        .into_iter()
        .find(|row| row.get("key") == Some(&Value::String(ACTIVE_THEME_KEY.to_owned())))
}

/// The `appearance.theme` row's id, if there is a row.
async fn setting_row(store: &Arc<dyn RhypeStore>) -> Option<ObjectId> {
    setting_object(store).await.map(|row| row.id)
}

/// The `appearance.theme` row's stored value, if there is a row.
async fn stored_setting(store: &Arc<dyn RhypeStore>) -> Option<String> {
    setting_object(store)
        .await
        .and_then(|row| match row.get("value") {
            Some(Value::String(raw)) => Some(raw.clone()),
            _ => None,
        })
}

/// Make `theme` the site's theme as a settings save does: the row written (updated, or
/// created when there is none) in one transaction with [`StoredThemes::guard_activation`],
/// committed through `store`.
async fn activate(
    themes: &StoredThemes,
    store: &Arc<dyn RhypeStore>,
    theme: &str,
) -> Result<(), StoredThemeError> {
    let row = store
        .scan(&TypeName::from(SETTING_TYPE))
        .await
        .unwrap()
        .into_iter()
        .find(|row| row.get("key") == Some(&Value::String(ACTIVE_THEME_KEY.to_owned())));
    let value = Value::String(format!("\"{theme}\""));
    let mut txn = Transaction::new();
    match row {
        Some(row) => {
            txn.update(
                SETTING_TYPE,
                row.id,
                FieldMap::from([("value".to_owned(), value)]),
            );
        }
        None => {
            txn.create(
                SETTING_TYPE,
                FieldMap::from([
                    ("key".to_owned(), Value::String(ACTIVE_THEME_KEY.to_owned())),
                    ("value".to_owned(), value),
                    ("autoload".to_owned(), Value::Bool(true)),
                ]),
            );
        }
    }
    themes.guard_activation(theme, &mut txn).await?;
    store.transaction(txn).await.map(|_| ()).map_err(Into::into)
}

/// Delete `id` while a save making it the site's commits between the delete's reads and its
/// commit: the delete loses, and asked again it is refused, as the theme is the site's.
async fn delete_loses_to_a_save(h: &Harness, id: &str) {
    let local = LocalThemes::default();
    let mut held = h.interposer.hold_next_transaction();
    let (deleted, ()) = tokio::join!(h.themes.delete_theme(&h.admin, id, &local), async {
        held.reached().await;
        activate(&h.direct(), &h.store, id)
            .await
            .expect("the save lands first");
        held.resume();
    });
    assert!(
        matches!(&deleted, Err(StoredThemeError::Conflict(m)) if m.contains("appearance.theme")),
        "{deleted:?}"
    );
    assert_eq!(h.state(id).await.deleted_at, None, "nothing was deleted");
    assert_eq!(stored_setting(&h.store).await, Some(format!("\"{id}\"")));
    let again = h.themes.delete_theme(&h.admin, id, &local).await;
    assert!(
        matches!(&again, Err(e) if e.code() == "invalid_input"
            && e.to_string().contains("the site uses")),
        "{again:?}"
    );
}

pub(super) async fn a_delete_loses_to_a_save_that_makes_the_theme_active(h: &Harness) {
    store_owned(h, "press").await;
    store_owned(h, "folio").await;
    // No `appearance.theme` row yet: the save creates it first.
    assert_eq!(stored_setting(&h.store).await, None);
    delete_loses_to_a_save(h, "press").await;
    // A row naming another theme: the save changes it first.
    activate(&h.direct(), &h.store, DEFAULT_THEME)
        .await
        .unwrap();
    delete_loses_to_a_save(h, "folio").await;
}

pub(super) async fn a_save_loses_to_a_delete_of_its_theme(h: &Harness) {
    store_owned(h, "press").await;
    // The row exists, so the save's write of it is a plain update: only its guard on the
    // theme's state can stop it.
    activate(&h.direct(), &h.store, DEFAULT_THEME)
        .await
        .unwrap();
    let before = stored_setting(&h.store).await;
    let interposed: Arc<dyn RhypeStore> = h.interposer.clone();
    let mut held = h.interposer.hold_next_transaction();
    let (saved, ()) = tokio::join!(activate(&h.themes, &interposed, "press"), async {
        held.reached().await;
        h.direct()
            .delete_theme(&h.admin, "press", &LocalThemes::default())
            .await
            .expect("the delete lands first");
        held.resume();
    });
    // The theme had no activation token when the save read it, so the delete created it
    // first and the save's create of it collides.
    assert!(
        matches!(
            saved,
            Err(StoredThemeError::Store(CoreError::Conflict(
                Conflict::Unique { .. }
            )))
        ),
        "{saved:?}"
    );
    assert_eq!(
        stored_setting(&h.store).await,
        before,
        "the site still uses the built-in"
    );
    // Read again, the save is refused: the theme is deleted.
    let again = activate(&h.themes, &h.store, "press").await;
    assert!(
        matches!(&again, Err(StoredThemeError::InvalidInput { field: Some(f), message, .. })
            if f == ACTIVE_THEME_KEY && message.contains("deleted")),
        "{again:?}"
    );
    // Restored, it can be the site's again.
    h.themes.restore_theme(&h.admin, "press").await.unwrap();
    activate(&h.themes, &h.store, "press").await.unwrap();
    assert_eq!(stored_setting(&h.store).await, Some("\"press\"".to_owned()));

    // Now the token exists: a delete landing between the save's reads and its commit bumps
    // it, so the save's guard on it fails.
    activate(&h.direct(), &h.store, DEFAULT_THEME)
        .await
        .unwrap();
    let mut held = h.interposer.hold_next_transaction();
    let (saved, ()) = tokio::join!(activate(&h.themes, &interposed, "press"), async {
        held.reached().await;
        h.direct()
            .delete_theme(&h.admin, "press", &LocalThemes::default())
            .await
            .expect("the delete lands first");
        held.resume();
    });
    assert!(
        matches!(
            saved,
            Err(StoredThemeError::Store(CoreError::Conflict(
                Conflict::Guard { .. }
            )))
        ),
        "{saved:?}"
    );
    assert_eq!(
        stored_setting(&h.store).await,
        Some(format!("\"{DEFAULT_THEME}\""))
    );
}

/// A theme with no stored lineage on this instance (a folder here whose id another
/// instance, without that folder, gave a store-owned theme): a save making it the site's
/// loses to that theme being created and deleted between the save's reads and its commit.
pub(super) async fn a_save_of_a_theme_with_no_lineage_loses_to_its_delete(h: &Harness) {
    assert!(h.themes.state("harbor").await.unwrap().is_none());
    let interposed: Arc<dyn RhypeStore> = h.interposer.clone();
    let mut held = h.interposer.hold_next_transaction();
    let (saved, ()) = tokio::join!(activate(&h.themes, &interposed, "harbor"), async {
        held.reached().await;
        let other = h.direct();
        fork_through(h, &other, "harbor").await;
        other
            .delete_theme(&h.admin, "harbor", &LocalThemes::default())
            .await
            .expect("the other instance deletes it");
        held.resume();
    });
    assert!(
        matches!(saved, Err(StoredThemeError::Store(CoreError::Conflict(_)))),
        "{saved:?}"
    );
    assert_eq!(
        stored_setting(&h.store).await,
        None,
        "the site names nothing"
    );
    let again = activate(&h.themes, &h.store, "harbor").await;
    assert!(
        matches!(&again, Err(StoredThemeError::InvalidInput { message, .. })
            if message.contains("deleted")),
        "{again:?}"
    );
}

/// A site that never saved its theme keeps no `appearance.theme` row through a delete, so
/// it goes on following the default, whatever the default becomes.
pub(super) async fn a_delete_writes_nothing_to_the_sites_theme(h: &Harness) {
    store_owned(h, "press").await;
    assert_eq!(stored_setting(&h.store).await, None);
    h.themes
        .delete_theme(&h.admin, "press", &LocalThemes::default())
        .await
        .expect("delete");
    assert_eq!(stored_setting(&h.store).await, None);
}

/// An `appearance.theme` row with no usable value reads, as the renderer reads it, as the
/// built-in, so it stops no delete.
pub(super) async fn a_corrupt_theme_setting_stops_no_delete(h: &Harness) {
    store_owned(h, "press").await;
    store_owned(h, "folio").await;
    // A row with no value at all.
    h.store
        .create(
            &TypeName::from(SETTING_TYPE),
            FieldMap::from([
                ("key".to_owned(), Value::String(ACTIVE_THEME_KEY.to_owned())),
                ("autoload".to_owned(), Value::Bool(true)),
            ]),
        )
        .await
        .unwrap();
    h.themes
        .delete_theme(&h.admin, "press", &LocalThemes::default())
        .await
        .expect("delete beside a row with no value");
    // A value that is JSON but names no theme.
    activate(&h.direct(), &h.store, DEFAULT_THEME)
        .await
        .unwrap();
    let row = setting_row(&h.store).await.expect("the row");
    h.store
        .update(
            &TypeName::from(SETTING_TYPE),
            row,
            FieldMap::from([("value".to_owned(), Value::String("5".to_owned()))]),
        )
        .await
        .unwrap();
    h.themes
        .delete_theme(&h.admin, "folio", &LocalThemes::default())
        .await
        .expect("delete beside a value that names no theme");
}

/// A save that switches the site between two other themes, landing between a delete's
/// reads and its commit, does not stop the delete.
pub(super) async fn a_delete_commits_beside_a_save_of_another_theme(h: &Harness) {
    store_owned(h, "press").await;
    store_owned(h, "folio").await;
    activate(&h.direct(), &h.store, DEFAULT_THEME)
        .await
        .unwrap();
    let local = LocalThemes::default();
    let mut held = h.interposer.hold_next_transaction();
    let (deleted, ()) = tokio::join!(h.themes.delete_theme(&h.admin, "press", &local), async {
        held.reached().await;
        activate(&h.direct(), &h.store, "folio")
            .await
            .expect("the save lands first");
        held.resume();
    });
    deleted.expect("the delete commits");
    assert!(h.state("press").await.deleted_at.is_some());
    assert_eq!(stored_setting(&h.store).await, Some("\"folio\"".to_owned()));
}
