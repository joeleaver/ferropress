//! The site's active theme (`appearance.theme`) against deleting a theme
//! (`docs/design/theme-editing-history.md`, section 11.6): the site can never be left naming
//! a deleted theme, however a delete and a settings save interleave, on any instance.
//!
//! Each side reads what the other writes and guards its own commit on it, in the store's own
//! transaction (`ferropress_core::txn`), so whichever commits second loses its guard:
//!
//! - **A delete** ([`StoredThemes::delete_theme`](super::StoredThemes::delete_theme)) checks
//!   the theme is not active, then commits guarded on the `appearance.theme` row still
//!   holding the value it read. A row that does not exist yet (a site that never saved its
//!   theme, so it uses the built-in) can only be guarded by creating it: the delete records
//!   the value the site already uses, and a settings save that creates the row first wins
//!   the row's `@unique` key, so the delete loses.
//! - **A save that makes a theme active** ([`StoredThemes::guard_activation`]) refuses a
//!   deleted theme, and stages a guard on the theme's `ThemeState.rev` as it read it (a
//!   write of that same `rev`, which changes nothing). A delete bumps `rev`, so a delete
//!   that commits first fails the save's guard.
//!
//! A theme with no `ThemeState` (the built-in, or a theme folder never edited here) gets no
//! guard: neither can be deleted, and a store-owned theme can't take the id of a folder or
//! of the built-in (`super::check_new_theme_id`).

use ferropress_core::SETTING_TYPE;
use ferropress_core::txn::{Guard, GuardValue, Transaction};
use ferropress_core::value::{FieldMap, ObjectId, Value};
use ferropress_render_form::{DEFAULT_THEME, SiteSettings};
use serde_json::Value as JsonValue;

use super::StoredThemes;
use super::commit::{Plan, Role};
use super::error::{Result, StoredThemeError};
use super::records::STATE_TYPE;

/// The `Setting` key naming the site's theme.
pub const ACTIVE_THEME_KEY: &str = "appearance.theme";

/// The `appearance.theme` row as a delete read it.
pub(super) struct ActiveTheme {
    /// The theme id the site uses, as the renderer reads it (the built-in when no row is
    /// stored, or its value does not parse).
    pub(super) theme: String,
    /// The row and its stored (JSON-encoded) value; `None` when there is no row.
    row: Option<(ObjectId, String)>,
}

impl StoredThemes {
    /// Read the site's active theme, with the row it comes from, for a delete to guard on.
    pub(super) async fn active_theme(&self) -> Result<ActiveTheme> {
        let row = self
            .find_one(SETTING_TYPE, "key", ACTIVE_THEME_KEY)
            .await?
            .and_then(|row| match row.get("value") {
                Some(Value::String(raw)) => Some((row.id, raw.clone())),
                _ => None,
            });
        let mut values = serde_json::Map::new();
        if let Some(parsed) = row
            .as_ref()
            .and_then(|(_, raw)| serde_json::from_str::<JsonValue>(raw).ok())
        {
            values.insert(ACTIVE_THEME_KEY.to_owned(), parsed);
        }
        Ok(ActiveTheme {
            theme: SiteSettings::from_values(&values).theme,
            row,
        })
    }

    /// Stage into `txn` what makes `theme_id` the site's theme only while it is not deleted
    /// (module docs): refused with `invalid_input` on `appearance.theme` for a deleted theme;
    /// for a theme with a stored lineage, a guard on its `ThemeState.rev`, so the
    /// transaction loses ([`Conflict::Guard`](ferropress_core::txn::Conflict::Guard)) if a
    /// delete commits first. The caller commits `txn` with the setting's own write in it,
    /// and on a conflict reads again and decides again.
    pub async fn guard_activation(&self, theme_id: &str, txn: &mut Transaction) -> Result<()> {
        let Some(state) = self.state(theme_id).await? else {
            return Ok(());
        };
        if state.deleted_at.is_some() {
            return Err(StoredThemeError::InvalidInput {
                message: format!(
                    "{theme_id} is a deleted theme; restore it (restore_theme) before the site \
                     can use it"
                ),
                field: Some(ACTIVE_THEME_KEY.to_owned()),
                problems: Vec::new(),
            });
        }
        txn.update_if(
            STATE_TYPE,
            state.id,
            FieldMap::from([("rev".to_owned(), Value::U64(state.rev))]),
            Guard::field_eq("rev", GuardValue::U64(state.rev)),
        );
        Ok(())
    }
}

impl ActiveTheme {
    /// Stage into `plan` the guard that the site still uses what was read (module docs):
    /// the row unchanged, or, with no row, the row created with the value the site uses.
    pub(super) fn stage_unchanged(&self, plan: &mut Plan) {
        match &self.row {
            Some((id, raw)) => plan.update_if(
                Role::Setting,
                SETTING_TYPE,
                *id,
                FieldMap::from([("value".to_owned(), Value::String(raw.clone()))]),
                Guard::field_eq("value", GuardValue::String(raw.clone())),
            ),
            None => plan.create(
                Role::Setting,
                SETTING_TYPE,
                FieldMap::from([
                    ("key".to_owned(), Value::String(ACTIVE_THEME_KEY.to_owned())),
                    (
                        "value".to_owned(),
                        Value::String(JsonValue::String(DEFAULT_THEME.to_owned()).to_string()),
                    ),
                    ("autoload".to_owned(), Value::Bool(true)),
                ]),
            ),
        }
    }
}
