//! Forks and lineage (`docs/design/theme-editing-surface.md`, sections 6.2 and 7): copy a
//! theme's revision, or the built-in, into a new store-owned theme (`fork_theme`), and the
//! themes a theme came from and the themes forked from it (`get_theme_lineage`).

use ferropress_render_form::DEFAULT_THEME;
use ferropress_serve::themes::gate::Severity;
use ferropress_serve::themes::stored::{ForkRequest, ForkSource, Lineage};

use super::super::wire::{AncestorDto, DescendantDto, ForkTheme, ForkedDto, LineageDto};
use super::{Refuse, editor, gate_site, rev, stored, token_names};
use crate::AppState;
use crate::admin::{AdminError, AuthedUser};

/// Fork theme `theme_id` (its revision `request.revision`, or its live one; the built-in
/// takes none) into a new store-owned theme `request.new_id` named `request.name`
/// (`fork_theme`). The fork goes through the validation gate and becomes live at its
/// revision 1, of source `fork`; activating it is a settings change, as for any theme.
///
/// Refused with 400 on `new_id` when the id is not free (the built-in's, a stored theme's,
/// a deleted theme's, or a folder's on this server) or not a theme id, on `name` when the
/// name is empty or too long, and with the gate's `problems` when the fork fails it; 404
/// when the source theme or revision does not exist or the source is deleted; 409 when
/// another writer took the id first.
pub async fn fork(
    state: &AppState,
    who: &AuthedUser,
    theme_id: &str,
    request: &ForkTheme,
) -> Result<ForkedDto, AdminError> {
    let editor = editor(who)?;
    let source = ForkSource::named(theme_id, request.revision).refused()?;
    let site = gate_site(state).await?;
    let local = state.local_themes.current();
    let forked = stored(state)
        .fork(
            &editor,
            ForkRequest {
                source,
                new_id: request.new_id.trim(),
                name: &request.name,
            },
            &local,
            &site,
        )
        .await
        .refused()?;
    let names = token_names(state, forked.revision.token()).await?;
    Ok(ForkedDto {
        id: forked.state.theme_id,
        revision: rev(&forked.revision, &names),
        warnings: forked
            .report
            .issues()
            .filter(|(_, issue)| issue.severity == Severity::Warning)
            .map(|(_, issue)| issue.clone())
            .collect(),
    })
}

/// The lineage of theme `theme_id` across forks (`get_theme_lineage`): its ancestors, root
/// first, and every theme forked from it, deleted themes included and marked. The built-in
/// and a file theme with no stored lineage yet have no ancestors and may have forks; an id
/// that names no theme at all is a 404.
pub async fn lineage(
    state: &AppState,
    who: &AuthedUser,
    theme_id: &str,
) -> Result<LineageDto, AdminError> {
    editor(who)?;
    let stored = stored(state);
    let known = theme_id == DEFAULT_THEME
        || stored.state(theme_id).await.refused()?.is_some()
        || state.theme.settings_of(theme_id).is_some()
        || state.local_themes.current().has_folder(theme_id);
    if !known {
        return Err(AdminError::NotFoundBecause(format!(
            "there is no theme {theme_id}"
        )));
    }
    Ok(lineage_dto(stored.lineage(theme_id).await.refused()?))
}

fn lineage_dto(lineage: Lineage) -> LineageDto {
    LineageDto {
        ancestors: lineage
            .ancestors
            .into_iter()
            .map(|a| AncestorDto {
                theme: a.theme_id,
                name: a.name,
                revision: a.revision,
                deleted: a.deleted,
                built_in: a.built_in,
                ferropress_version: a.ferropress_version,
            })
            .collect(),
        descendants: lineage
            .descendants
            .into_iter()
            .map(|d| DescendantDto {
                theme: d.theme_id,
                name: d.name,
                forked_from_revision: d.forked_from_revision,
                deleted: d.deleted,
                forked_from_theme: d.forked_from_theme,
                depth: d.depth,
                store_owned: d.store_owned,
            })
            .collect(),
    }
}
