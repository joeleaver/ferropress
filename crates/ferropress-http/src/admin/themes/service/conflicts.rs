//! Each conflicted file's three versions, base, ours and theirs, with their content
//! (`get_theme_conflicts`; the admin's three-pane conflict view,
//! `docs/design/theme-editing-surface.md`, section 6.1).

use super::super::wire::{ConflictFileDto, ConflictFilesDto};
use super::files::content_of;
use super::{Refuse, editor, stored};
use crate::AppState;
use crate::admin::{AdminError, AuthedUser};

/// The conflicted files of theme `theme_id`, in path order: the draft's open conflicts
/// (ours is the draft's version), then the waiting deploy's that the draft does not hold
/// open (ours is live's; a resolved one stays listed while the deploy waits). Empty when
/// nothing conflicts; 404 for a theme with no stored revisions.
pub async fn conflicts(
    state: &AppState,
    who: &AuthedUser,
    theme_id: &str,
) -> Result<ConflictFilesDto, AdminError> {
    editor(who)?;
    let stored = stored(state);
    if stored.state(theme_id).await.refused()?.is_none() {
        return Err(AdminError::NotFoundBecause(format!(
            "theme {theme_id} has no stored revisions"
        )));
    }
    let sides = stored.conflict_sides(theme_id).await.refused()?;
    Ok(ConflictFilesDto {
        files: sides
            .into_iter()
            .map(|c| ConflictFileDto {
                path: c.path,
                origin: c.origin.as_str(),
                base: c.base.map(content_of),
                ours: c.ours.map(content_of),
                theirs: c.theirs.map(content_of),
            })
            .collect(),
    })
}
