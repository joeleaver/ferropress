//! Deleting and restoring a store-owned theme (`docs/design/theme-editing-surface.md`,
//! sections 6.1 and 7.1; `theme-editing-history.md`, section 11.6): `delete_theme`,
//! `restore_theme`, and the deleted themes the admin lists with Restore.
//!
//! A delete hides the theme and keeps all of it (revisions, draft, options), so a restore
//! brings it back as it was. Its forks are left alone: each is a whole copy that keeps
//! serving, and its lineage keeps naming the deleted source, marked deleted.

use ferropress_core::actor::TokenRef;
use ferropress_core::theme_audit::{self, ThemeAction};

use super::super::wire::{DeletedThemeDto, Empty};
use super::{Refuse, editor, stored, token_dto, token_names};
use crate::AppState;
use crate::admin::{AdminError, AuthedUser};

/// Delete store-owned theme `theme_id` (`delete_theme`), keeping its history.
///
/// Refused with 400 for the built-in, a file theme (its folder is the theme), the theme the
/// site uses (`appearance.theme`), and a theme already deleted, each saying why; 404 for an
/// id that names no theme; 409 when the theme changed meanwhile.
pub async fn delete_theme(
    state: &AppState,
    who: &AuthedUser,
    theme_id: &str,
) -> Result<Empty, AdminError> {
    let editor = editor(who)?;
    let local = state.local_themes.current();
    stored(state)
        .delete_theme(&editor, theme_id, &local)
        .await
        .refused()?;
    Ok(Empty {})
}

/// Restore deleted theme `theme_id` (`restore_theme`): it serves its live revision again,
/// with its draft and options as they were.
///
/// Refused with 400 for a theme that is not deleted, 404 for an id with no stored lineage,
/// and 409 when the theme changed meanwhile.
pub async fn restore_theme(
    state: &AppState,
    who: &AuthedUser,
    theme_id: &str,
) -> Result<Empty, AdminError> {
    let editor = editor(who)?;
    stored(state)
        .restore_theme(&editor, theme_id)
        .await
        .refused()?;
    Ok(Empty {})
}

/// The deleted themes (`list_deleted_themes`), the most recently deleted first, each with
/// who deleted it (the latest `delete_theme` row of its audit trail).
pub async fn deleted_themes(
    state: &AppState,
    who: &AuthedUser,
) -> Result<Vec<DeletedThemeDto>, AdminError> {
    editor(who)?;
    let stored = stored(state);
    let mut out = Vec::new();
    for theme in stored.deleted_themes().await.refused()? {
        // `deleted_themes` lists only deleted themes.
        let Some(deleted_at) = theme.deleted_at else {
            continue;
        };
        let deletion = theme_audit::list(state.store.as_ref(), &theme.theme_id)
            .await?
            .into_iter()
            .filter(|row| row.action == Some(ThemeAction::DeleteTheme))
            .max_by_key(|row| row.at);
        let token: Option<TokenRef> = deletion.as_ref().and_then(|row| row.via_token.clone());
        let names = token_names(state, token).await?;
        let first = stored.revision(&theme.theme_id, 1).await.refused()?;
        out.push(DeletedThemeDto {
            id: theme.theme_id,
            name: theme.name,
            deleted_at,
            deleted_by: deletion.as_ref().map(|row| row.author_name.clone()),
            via_token: deletion
                .and_then(|row| row.via_token)
                .map(|token| token_dto(token, &names)),
            live_revision: theme.live,
            head: theme.head,
            forked_from: (!first.forked_from_theme.is_empty()).then_some(first.forked_from_theme),
        });
    }
    Ok(out)
}
