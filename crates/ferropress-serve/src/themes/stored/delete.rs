//! Deleting and restoring a store-owned theme (`docs/design/theme-editing.md`, section 3.2,
//! and `theme-editing-history.md`, section 11.6).
//!
//! **Delete** hides a store-owned theme (a fork or an import) that the site is not using: it
//! sets `ThemeState.deleted_at` and keeps everything else, its revisions, its draft, its
//! blobs and its theme options, so the delete can be undone. Every instance stops serving
//! it when the `ThemeState` change reaches it (`crate::themes::live`), its id stays reserved
//! ([`check_new_theme_id`](super::check_new_theme_id)), every write to it is refused, and its
//! history stays readable.
//!
//! What it refuses, each with the reason: the built-in (it ships with Ferropress), a file
//! theme (its files on disk are the theme; it goes when its folder does), the theme the site
//! uses (`appearance.theme`, read from the store, so the answer is the site's and not this
//! instance's), and a theme already deleted.
//!
//! **Forks are left alone.** A fork is a full copy with its own tree, so it keeps serving and
//! keeps its history; its lineage still names the deleted source, greyed and followable, and
//! a diff against the source's revisions still works. Only a new fork *of* the deleted
//! theme is refused. Restoring the source changes nothing for them.
//!
//! **Restore** clears `deleted_at`: the theme serves its live revision again, with its draft
//! and options as they were.
//!
//! Both are one transaction guarded on `ThemeState.rev` (which they bump, so a publish or
//! revert racing a delete loses its own guard rather than landing on a deleted theme), with
//! their `ThemeChange` audit row (`delete_theme` or `restore_theme`) staged into it. A
//! delete also bumps the theme's activation token, which a settings save that makes the
//! theme the site's bumps too, so a delete and a save racing can't leave the site naming a
//! deleted theme ([`super::active`]).

use ferropress_core::theme_audit::{self, ChangeTarget, ThemeAction, ThemeChange};
use ferropress_core::theme_editor::ThemeEditor;
use ferropress_core::txn::{Guard, GuardValue};
use ferropress_core::value::{FieldMap, Value};
use ferropress_render_form::DEFAULT_THEME;

use super::active::ActivationToken;
use super::commit::{Outcome, Plan, Role, commit};
use super::error::{Result, StoredThemeError};
use super::records::{Origin, STATE_TYPE, ThemeState};
use super::status::LocalThemes;
use super::{StoredThemes, now_ms};

impl StoredThemes {
    /// Delete store-owned theme `theme_id`, as `editor` (module docs). `local` is this
    /// server's theme folders, for naming a folder theme as one in the refusal.
    ///
    /// Refused with `invalid_input` for the built-in, a file theme, the site's active theme
    /// and a theme already deleted; with `not_found` for an id that names no theme; and with
    /// `conflict` when the theme changed meanwhile (re-read and decide again). Answers the
    /// theme's state as deleted.
    pub async fn delete_theme(
        &self,
        editor: &ThemeEditor,
        theme_id: &str,
        local: &LocalThemes,
    ) -> Result<ThemeState> {
        let refuse = |message: String| Err(StoredThemeError::invalid(message));
        if theme_id == DEFAULT_THEME {
            return refuse(format!(
                "{theme_id} is the built-in theme, which ships with Ferropress and can't be \
                 deleted; only a theme kept in the store (a fork or an import) can be"
            ));
        }
        let Some(state) = self.state(theme_id).await? else {
            return if local.has_folder(theme_id) {
                refuse(file_theme_refusal(theme_id))
            } else {
                Err(StoredThemeError::NotFound(format!(
                    "there is no theme {theme_id}"
                )))
            };
        };
        if state.deleted_at.is_some() {
            return refuse(format!(
                "{theme_id} is already deleted; restore_theme brings it back"
            ));
        }
        if state.origin == Origin::Files {
            return refuse(file_theme_refusal(theme_id));
        }
        // The token before the site's theme: a save that makes this theme the site's after
        // this read bumps it, so the delete loses; one before it is seen just below.
        let token = self.activation_token(theme_id).await?;
        if self.active_theme().await? == theme_id {
            return refuse(format!(
                "{theme_id} is the theme the site uses; switch the site to another theme \
                 (appearance.theme) before deleting it"
            ));
        }
        self.set_deleted(editor, &state, Some((now_ms(), &token)))
            .await
    }

    /// Restore deleted theme `theme_id`, as `editor` (module docs).
    ///
    /// Refused with `invalid_input` for a theme that is not deleted, with `not_found` for an
    /// id with no stored lineage, and with `conflict` when the theme changed meanwhile.
    /// Answers the theme's state as restored.
    pub async fn restore_theme(&self, editor: &ThemeEditor, theme_id: &str) -> Result<ThemeState> {
        let Some(state) = self.state(theme_id).await? else {
            return Err(StoredThemeError::NotFound(format!(
                "there is no deleted theme {theme_id}"
            )));
        };
        if state.deleted_at.is_none() {
            return Err(StoredThemeError::invalid(format!(
                "{theme_id} is not deleted, so there is nothing to restore"
            )));
        }
        self.set_deleted(editor, &state, None).await
    }

    /// Every deleted theme's state, the most recently deleted first (then by id).
    pub async fn deleted_themes(&self) -> Result<Vec<ThemeState>> {
        let mut deleted: Vec<ThemeState> = self
            .states()
            .await?
            .states
            .into_iter()
            .filter(|state| state.deleted_at.is_some())
            .collect();
        deleted.sort_by(|a, b| {
            b.deleted_at
                .cmp(&a.deleted_at)
                .then_with(|| a.theme_id.cmp(&b.theme_id))
        });
        Ok(deleted)
    }

    /// Set (`Some`, with the theme's activation token as the delete read it) or clear
    /// (`None`) `state`'s `deleted_at`, guarded on its `rev`, with the audit row saying which.
    /// A delete also bumps the token, guarded on what it read (`super::active`).
    async fn set_deleted(
        &self,
        editor: &ThemeEditor,
        state: &ThemeState,
        delete: Option<(i64, &ActivationToken)>,
    ) -> Result<ThemeState> {
        let deleted_at = delete.map(|(at, _)| at);
        let mut plan = Plan::new();
        if let Some((_, token)) = delete {
            plan.stage(Role::Activation, |txn| token.stage_bump(txn));
        }
        plan.update_if(
            Role::State,
            STATE_TYPE,
            state.id,
            FieldMap::from([
                (
                    "deleted_at".to_owned(),
                    deleted_at.map_or(Value::Null, Value::DateTime),
                ),
                ("rev".to_owned(), Value::U64(state.rev + 1)),
            ]),
            Guard::field_eq("rev", GuardValue::U64(state.rev)),
        );
        let action = if deleted_at.is_some() {
            ThemeAction::DeleteTheme
        } else {
            ThemeAction::RestoreTheme
        };
        plan.audit(|tx| {
            let change = ThemeChange {
                theme_id: state.theme_id.clone(),
                action,
                paths: Vec::new(),
                target: ChangeTarget::Theme,
            };
            theme_audit::stage(tx, editor.actor(), &change, now_ms());
        });
        match commit(self.store.as_ref(), plan).await? {
            Outcome::Committed(_) => Ok(ThemeState {
                deleted_at,
                rev: state.rev + 1,
                ..state.clone()
            }),
            Outcome::Lost(Role::Activation) => Err(StoredThemeError::Conflict(format!(
                "{} was made the site's theme (appearance.theme) while it was being deleted; \
                 look again and retry",
                state.theme_id
            ))),
            Outcome::Lost(_) | Outcome::RetryObjects => Err(StoredThemeError::Conflict(format!(
                "theme {} changed while it was being {}; look again and retry",
                state.theme_id,
                if deleted_at.is_some() {
                    "deleted"
                } else {
                    "restored"
                }
            ))),
        }
    }
}

/// Why a file theme can't be deleted here.
fn file_theme_refusal(theme_id: &str) -> String {
    format!(
        "{theme_id} is a theme folder in the site's files, which are the theme: remove the \
         folder from the site's themes and deploy to delete it; only a theme kept in the store \
         (a fork or an import) can be deleted here"
    )
}
