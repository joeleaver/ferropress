//! A delete racing a settings save that makes the same theme the site's
//! (`super::super::active`): whichever commits second loses its guard, so the site never
//! names a deleted theme, with the `appearance.theme` row absent (the site never saved its
//! theme) or present.

use std::sync::Arc;

use ferropress_core::SETTING_TYPE;
use ferropress_core::error::CoreError;
use ferropress_core::store::RhypeStore;
use ferropress_core::txn::{Conflict, Transaction};
use ferropress_core::value::{FieldMap, TypeName, Value};
use ferropress_render_form::DEFAULT_THEME;

use super::super::{
    ACTIVE_THEME_KEY, ForkRequest, ForkSource, LocalThemes, StoredThemeError, StoredThemes,
};
use super::*;

/// Fork the built-in as `id`, a store-owned theme the site does not use.
async fn store_owned(h: &Harness, id: &str) {
    h.themes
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

/// The `appearance.theme` row's stored value, if there is a row.
async fn stored_setting(store: &Arc<dyn RhypeStore>) -> Option<String> {
    store
        .scan(&TypeName::from(SETTING_TYPE))
        .await
        .unwrap()
        .into_iter()
        .find(|row| row.get("key") == Some(&Value::String(ACTIVE_THEME_KEY.to_owned())))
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
}
