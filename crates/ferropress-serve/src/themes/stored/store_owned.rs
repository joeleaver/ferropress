//! The id rule for a new store-owned theme (`docs/design/theme-editing.md`, sections 3.2 and
//! 3.7, and `docs/design/theme-editing-history.md`, section 11.6): a fork or a zip import
//! makes a theme that lives only in the store, under an id nothing else on the site holds.
//!
//! An id is taken when it is:
//! - the built-in theme's ([`DEFAULT_THEME`]), which only forks may copy, never shadow;
//! - a folder's in this server's themes dir, loaded or failing (a stored theme would hide
//!   it, and section 3.7 keeps a stored theme from ever replacing a folder silently in
//!   either direction);
//! - any theme with a lineage in the store, a file theme or a store-owned one, deleted
//!   included: a deleted theme's id stays reserved so its forks' lineage stays readable and
//!   the delete can be undone (section 11.6).
//!
//! An id is also refused while theme options are stored under it (`theme.<id>.*`
//! settings), left by a theme folder that was removed before it was ever stored: the new
//! theme's options start empty, and must not inherit a stranger's
//! ([`StoredThemes::check_no_leftover_options`]).
//!
//! The id check reads what the caller already holds, so it costs no store round trip of its
//! own. Two writers racing for one free id are settled by `create_lineage`, whose
//! `ThemeState` is unique on `theme_id`: the loser gets `conflict` and nothing is written.

use ferropress_core::SETTING_TYPE;
use ferropress_core::entity::setting::{is_valid_plugin_id, theme_setting_prefix};
use ferropress_core::value::{TypeName, Value};
use ferropress_render_form::DEFAULT_THEME;

use super::StoredThemes;
use super::error::{Result, StoredThemeError};
use super::records::ThemeState;
use super::status::LocalThemes;

/// Refuse `id` as a new store-owned theme's id unless it is well formed and free (module
/// docs). `field` names the request field the id came from, for the refusal; `local` is
/// this server's latest folder scan, and `existing_state` the store's `ThemeState` for `id`
/// if there is one.
pub fn check_new_theme_id(
    id: &str,
    field: &str,
    local: &LocalThemes,
    existing_state: Option<&ThemeState>,
) -> Result<()> {
    let refuse = |message: String| {
        Err(StoredThemeError::InvalidInput {
            message,
            field: Some(field.to_owned()),
            problems: Vec::new(),
        })
    };
    if !is_valid_plugin_id(id) {
        return refuse(format!(
            "{id:?} is not a theme id: use letters, digits, '-' and '_'"
        ));
    }
    if id == DEFAULT_THEME {
        return refuse(format!(
            "{id:?} is the built-in theme's id; choose another id for the new theme"
        ));
    }
    if local.has_folder(id) {
        return refuse(format!(
            "a theme folder on this server already has the id {id:?}; choose another id"
        ));
    }
    if let Some(state) = existing_state {
        return refuse(if state.deleted_at.is_some() {
            format!(
                "{id:?} belongs to a deleted theme, whose id stays reserved so it can be \
                 restored; choose another id"
            )
        } else {
            format!("a theme with the id {id:?} already exists; choose another id")
        });
    }
    Ok(())
}

impl StoredThemes {
    /// Refuse `id` for a new store-owned theme while theme options are stored under it
    /// (module docs), on request field `field`. One scan of the small `Setting` table, made
    /// only when a fork or an import creates a theme.
    pub(super) async fn check_no_leftover_options(&self, id: &str, field: &str) -> Result<()> {
        let prefix = theme_setting_prefix(id);
        let settings = self.store.scan(&TypeName::from(SETTING_TYPE)).await?;
        let leftover = settings.iter().any(
            |row| matches!(row.get("key"), Some(Value::String(key)) if key.starts_with(&prefix)),
        );
        if leftover {
            return Err(StoredThemeError::InvalidInput {
                message: format!(
                    "theme options saved under the id {id:?} remain from a theme that is gone; \
                     choose another id"
                ),
                field: Some(field.to_owned()),
                problems: Vec::new(),
            });
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::themes::stored::records::Origin;
    use ferropress_core::value::ObjectId;

    fn state(deleted: bool) -> ThemeState {
        ThemeState {
            id: ObjectId(1),
            theme_id: "taken".into(),
            origin: Origin::Store,
            name: "Taken".into(),
            head: 1,
            live: 1,
            newest_base: String::new(),
            newest_built_at: None,
            pending_rebase: None,
            runtime_failures: None,
            failures_rev: 0,
            deleted_at: deleted.then_some(1),
            rev: 1,
        }
    }

    fn refusal(result: Result<()>) -> (String, Option<String>) {
        match result {
            Err(StoredThemeError::InvalidInput { message, field, .. }) => (message, field),
            other => panic!("expected invalid_input, got {other:?}"),
        }
    }

    #[test]
    fn a_free_well_formed_id_is_accepted() {
        check_new_theme_id("big-and-bold_2", "new_id", &LocalThemes::default(), None).unwrap();
    }

    #[test]
    fn malformed_built_in_and_stored_ids_are_refused_on_the_field() {
        let local = LocalThemes::default();
        for bad in ["", "a.b", "../x", "a b", "é"] {
            let (_, field) = refusal(check_new_theme_id(bad, "new_id", &local, None));
            assert_eq!(field.as_deref(), Some("new_id"), "{bad:?}");
        }
        let (message, _) = refusal(check_new_theme_id(DEFAULT_THEME, "id", &local, None));
        assert!(message.contains("built-in"), "{message}");
        let (message, field) = refusal(check_new_theme_id(
            "taken",
            "theme.toml",
            &local,
            Some(&state(false)),
        ));
        assert!(message.contains("already exists"), "{message}");
        assert_eq!(field.as_deref(), Some("theme.toml"));
        let (message, _) = refusal(check_new_theme_id(
            "taken",
            "id",
            &local,
            Some(&state(true)),
        ));
        assert!(message.contains("deleted"), "{message}");
    }

    #[test]
    fn a_folder_id_is_refused_whether_or_not_the_folder_loads() {
        use crate::themes::files::ThemeFiles;
        use crate::themes::stored::{FailedFolder, FolderScan, FolderTheme};
        let scan = FolderScan {
            loaded: vec![FolderTheme {
                theme_id: "on-disk".into(),
                name: "On disk".into(),
                dir: "/themes/on-disk".into(),
                files: ThemeFiles::default(),
            }],
            failed: vec![FailedFolder {
                dir: "/themes/broken".into(),
                theme_id: Some("broken".into()),
                error: "does not load".into(),
                host: false,
            }],
        };
        let local = LocalThemes::from_scan(&scan);
        for id in ["on-disk", "broken"] {
            let (message, _) = refusal(check_new_theme_id(id, "id", &local, None));
            assert!(message.contains("folder"), "{id}: {message}");
        }
    }
}
