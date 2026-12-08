//! The site's active theme (`appearance.theme`) against deleting a theme
//! (`docs/design/theme-editing-history.md`, section 11.6): the site can never be left naming
//! a deleted theme, however a delete and a settings save interleave, on any instance.
//!
//! Both sides meet on one row per theme id, its **activation token** (a `ThemeActivation`
//! row: the id, unique, and a count). A delete of a theme, and a save that makes a theme the
//! site's, each read the theme's token **first**, then decide from what they read after it,
//! and commit with the token bumped, guarded on the count they read (or with the token
//! created, when there was none, which only one writer can do: `theme_id` is `@unique`).
//! So of a delete and a save of the same theme, whichever commits second loses its guard,
//! in the store's own transaction (`ferropress_core::txn`), and reads again:
//!
//! - **A delete** ([`StoredThemes::delete_theme`](super::StoredThemes::delete_theme)) reads
//!   the token, then the site's theme, and refuses the theme the site uses. A save that made
//!   the theme the site's after the delete read the token has bumped it, so the delete
//!   loses; a save that did so before is seen when the delete reads the site's theme.
//! - **A save that makes a theme the site's** ([`StoredThemes::guard_activation`]) reads the
//!   token, then the theme's state, and refuses a deleted theme. A delete that committed
//!   after the save read the token has bumped it, so the save loses; one that committed
//!   before is seen in the state.
//!
//! What this does not need, and so does not do:
//!
//! - **No write to `appearance.theme` from a delete.** A site that never saved its theme
//!   keeps using the default, whatever the default becomes; a row whose value is corrupt is
//!   read the way the renderer reads it (the built-in), so it blocks nothing.
//! - **No conflict with an unrelated save.** A save bumps only the token of the theme it
//!   makes the site's, so a delete of any other theme commits beside it.
//! - **No dependence on a stored lineage.** The token exists, or is created, for any theme
//!   id, so the guard holds for a theme with no `ThemeState` too (a folder on one instance
//!   whose id another instance, without that folder, gave a store-owned theme). Only the
//!   built-in gets no token: it can never be deleted.

use ferropress_core::txn::{Guard, GuardValue, Transaction};
use ferropress_core::value::{FieldMap, ObjectId, Value};
use ferropress_render_form::{DEFAULT_THEME, SiteSettings};

use super::StoredThemes;
use super::error::{Result, StoredThemeError};

/// The `Setting` key naming the site's theme.
pub const ACTIVE_THEME_KEY: &str = "appearance.theme";

/// The type name of a theme id's activation token (module docs).
pub const ACTIVATION_TYPE: &str = "ThemeActivation";

/// A theme id's activation token as read (module docs).
pub(super) struct ActivationToken {
    theme_id: String,
    /// The row and its count; `None` when the theme has no token yet.
    row: Option<(ObjectId, u64)>,
}

impl StoredThemes {
    /// Read `theme_id`'s activation token. Read it before whatever the decision it guards is
    /// made from (module docs).
    pub(super) async fn activation_token(&self, theme_id: &str) -> Result<ActivationToken> {
        let row = match self.find_one(ACTIVATION_TYPE, "theme_id", theme_id).await? {
            None => None,
            Some(row) => match row.get("n") {
                Some(Value::U64(n)) => Some((row.id, *n)),
                other => {
                    return Err(StoredThemeError::corrupt(format!(
                        "{ACTIVATION_TYPE} {theme_id} has no count (n: {other:?})"
                    )));
                }
            },
        };
        Ok(ActivationToken {
            theme_id: theme_id.to_owned(),
            row,
        })
    }

    /// The theme the site uses, read exactly as the renderer reads it
    /// ([`crate::load_values`] and [`SiteSettings`]): the built-in when the site never saved
    /// one, or when the stored value does not name one.
    pub(super) async fn active_theme(&self) -> Result<String> {
        let values = crate::load_values(&self.store).await?;
        Ok(SiteSettings::from_values(&values).theme)
    }

    /// Stage into `txn` what makes `theme_id` the site's theme only while it is not deleted
    /// (module docs): refused with `invalid_input` on `appearance.theme` for a deleted theme;
    /// otherwise the theme's activation token bumped, or created, guarded, so the
    /// transaction loses ([`Conflict`](ferropress_core::txn::Conflict)) if a delete of the
    /// theme commits first. The caller commits `txn` with the setting's own write in it, and
    /// on a conflict reads again and decides again.
    pub async fn guard_activation(&self, theme_id: &str, txn: &mut Transaction) -> Result<()> {
        if theme_id == DEFAULT_THEME {
            return Ok(());
        }
        // The token first: a delete that commits after this read bumps it.
        let token = self.activation_token(theme_id).await?;
        if let Some(state) = self.state(theme_id).await?
            && state.deleted_at.is_some()
        {
            return Err(StoredThemeError::InvalidInput {
                message: format!(
                    "{theme_id} is a deleted theme; restore it (restore_theme) before the site \
                     can use it"
                ),
                field: Some(ACTIVE_THEME_KEY.to_owned()),
                problems: Vec::new(),
            });
        }
        token.stage_bump(txn);
        Ok(())
    }
}

impl ActivationToken {
    /// Stage into `txn` the token bumped from the count read, guarded on that count, or
    /// created with count 1 when there was none (module docs).
    pub(super) fn stage_bump(&self, txn: &mut Transaction) {
        match self.row {
            Some((id, n)) => {
                txn.update_if(
                    ACTIVATION_TYPE,
                    id,
                    FieldMap::from([("n".to_owned(), Value::U64(n + 1))]),
                    Guard::field_eq("n", GuardValue::U64(n)),
                );
            }
            None => {
                txn.create(
                    ACTIVATION_TYPE,
                    FieldMap::from([
                        ("theme_id".to_owned(), Value::String(self.theme_id.clone())),
                        ("n".to_owned(), Value::U64(1)),
                    ]),
                );
            }
        }
    }
}
