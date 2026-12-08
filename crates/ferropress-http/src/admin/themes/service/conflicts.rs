//! Each conflicted file's three versions, base, ours and theirs, with their content
//! (`get_theme_conflicts`; the admin's three-pane conflict view,
//! `docs/design/theme-editing-surface.md`, section 6.1).

use ferropress_serve::themes::stored::Choice;

use super::super::wire::{ConflictFileDto, ConflictFilesDto, MergedDto};
use super::files::content_of;
use super::{Refuse, editor, stored};
use crate::AppState;
use crate::admin::{AdminError, AuthedUser};

/// The conflicted files of theme `theme_id`, in path order: the draft's conflicts, open or
/// resolved there (ours is the draft's version), and the waiting deploy's that the draft
/// does not hold: what bringing it into the draft would ask (ours is the draft's version),
/// or, with no draft, its conflicts with live (ours is live's). Each comes with its proposed
/// line merge. Empty when nothing
/// conflicts; 404 for a theme with no stored revisions.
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
                resolved: c.resolved.map(resolved_as),
                merged: c.merged.map(|m| MergedDto {
                    conflicts: m.conflicts,
                    content: m.text,
                }),
            })
            .collect(),
    })
}

/// How a resolution reads on the wire: the side kept, as `keep` names it, or `"edited"`.
fn resolved_as(choice: Choice) -> &'static str {
    match choice {
        Choice::KeepOurs => "ours",
        Choice::TakeTheirs => "theirs",
        Choice::Edited => "edited",
    }
}
