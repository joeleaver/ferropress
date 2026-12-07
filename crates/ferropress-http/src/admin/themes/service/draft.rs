//! The draft: write and delete files, discard it, reset files to the base, bring it up to
//! date (rebase), and resolve its conflicts (keep ours or take theirs).

use base64::Engine;
use base64::engine::general_purpose::STANDARD;

use ferropress_serve::themes::gate::{self, Issue, Severity};
use ferropress_serve::themes::stored::{
    At, Draft, FileChange, LineageStatus, LocalFiles, LocalThemes, RebaseTarget, Resolution,
    StoredThemes,
};

use super::super::wire::{
    DraftVersion, DraftWritten, Empty, QuickCheck, RebaseDraft, RebaseDto, ResetFiles,
    ResolveConflicts, ResolvedDto, WriteFiles,
};
use super::{Refuse, conflict_dto, editor, split, stored};
use crate::AppState;
use crate::admin::{AdminError, AuthedUser};

/// Write and delete files in theme `theme_id`'s draft (`write_theme_files`): `draft_version`
/// 0 starts a draft from the live revision, any other must be the draft's current version
/// (409 otherwise). Every file is checked against the limits before anything is written,
/// and a refused write lists every file's problems. Writing a conflicted path resolves it.
///
/// Answers the new version and the quick check: whether the draft, as written, loads (its
/// manifest, templates and sample renders). The full gate runs on validate and publish.
pub async fn write_files(
    state: &AppState,
    who: &AuthedUser,
    theme_id: &str,
    request: &WriteFiles,
) -> Result<DraftWritten, AdminError> {
    let editor = editor(who)?;
    let changes = request
        .files
        .iter()
        .map(file_change)
        .collect::<Result<Vec<_>, _>>()?;
    let stored = stored(state);
    let draft = stored
        .write_files(&editor, theme_id, request.draft_version, &changes)
        .await
        .refused()?;
    let issues = match stored.files_at(theme_id, At::Draft).await {
        Ok(files) => gate::quick_check(theme_id, files).await,
        // The write committed; only its check could not read the draft back. Say so as the
        // check's answer rather than failing a write that landed.
        Err(e) => {
            tracing::warn!(theme = theme_id, error = %e, "reading a draft back for its quick check");
            vec![Issue {
                severity: Severity::Error,
                check: "quick-check".to_owned(),
                path: None,
                line: None,
                page: None,
                message: format!("the draft could not be read back to check it: {e}"),
            }]
        }
    };
    let (errors, warnings) = split(issues);
    Ok(DraftWritten {
        draft_version: draft.version,
        quick_check: QuickCheck { errors, warnings },
    })
}

/// One file of a write: exactly one of `content`, `content_base64` or `delete: true`.
fn file_change(file: &super::super::wire::FileWrite) -> Result<FileChange, AdminError> {
    let path = file.path.clone();
    let invalid = |message: String| AdminError::BadRequest(message).on_field(path.clone());
    match (&file.content, &file.content_base64, file.delete) {
        (Some(text), None, false) => Ok(FileChange::Write {
            path,
            content: text.as_bytes().to_vec(),
        }),
        (None, Some(encoded), false) => match STANDARD.decode(encoded.as_bytes()) {
            Ok(content) => Ok(FileChange::Write { path, content }),
            Err(e) => Err(invalid(format!(
                "{}: content_base64 is not valid base64: {e}",
                file.path
            ))),
        },
        (None, None, true) => Ok(FileChange::Delete { path }),
        _ => Err(invalid(format!(
            "{}: give exactly one of content, content_base64 or delete: true",
            file.path
        ))),
    }
}

/// Discard theme `theme_id`'s draft if it is still at `draft_version` (`discard_theme_draft`).
pub async fn discard_draft(
    state: &AppState,
    who: &AuthedUser,
    theme_id: &str,
    draft_version: u64,
) -> Result<Empty, AdminError> {
    let editor = editor(who)?;
    stored(state)
        .discard_draft(&editor, theme_id, draft_version)
        .await
        .refused()?;
    Ok(Empty {})
}

/// Put the base's version of `paths` (every changed file if absent) into the draft
/// (`reset_theme_files`). A path the base lacks is removed; resetting a conflicted file
/// resolves it with the base's version.
pub async fn reset_files(
    state: &AppState,
    who: &AuthedUser,
    theme_id: &str,
    request: &ResetFiles,
) -> Result<DraftVersion, AdminError> {
    let editor = editor(who)?;
    let draft = stored(state)
        .reset_files(
            &editor,
            theme_id,
            request.draft_version,
            request.paths.as_deref(),
        )
        .await
        .refused()?;
    Ok(DraftVersion {
        draft_version: draft.version,
    })
}

/// Bring the draft up to date (`rebase_theme`), starting one if there is none.
///
/// With `onto_disk_base`, onto this instance's own files, which become the newest base only
/// when the draft is published (section 3.4, step 5); refused with 409 if this instance's
/// files are not the base the caller saw. With `onto_live`, onto the live revision and a
/// waiting deploy's files. With neither, the target follows the theme's state: when this
/// instance's files are an older recorded base and no deploy is waiting (the "older
/// version" hold, `base.this_server` "older": a deploy brought back files the site had
/// already seen, as a git revert does, and nothing went live), onto those files, exactly as
/// if their base had been passed; otherwise onto the live revision and a waiting deploy's
/// files. The answer's `onto_disk_base` says which.
pub async fn rebase(
    state: &AppState,
    who: &AuthedUser,
    theme_id: &str,
    request: &RebaseDraft,
) -> Result<RebaseDto, AdminError> {
    let editor = editor(who)?;
    let local = state.local_themes.current();
    let stored = stored(state);
    let disk_base = match (&request.onto_disk_base, request.onto_live) {
        (Some(_), true) => {
            return Err(AdminError::BadRequest(
                "give onto_disk_base or onto_live, not both".to_owned(),
            )
            .on_field("onto_live"));
        }
        (Some(seen_base), false) => Some(seen_base.clone()),
        (None, true) => None,
        (None, false) => older_disk_base(&stored, theme_id, &local).await?,
    };
    let target = match &disk_base {
        Some(seen_base) => RebaseTarget::Files {
            seen_base,
            local: &local,
        },
        None => RebaseTarget::Live,
    };
    let rebased = stored
        .rebase_draft(&editor, theme_id, target)
        .await
        .refused()?;
    Ok(RebaseDto {
        draft_version: rebased.draft.version,
        merged: rebased.merged,
        conflicts: rebased.conflicts.iter().map(conflict_dto).collect(),
        older_versions: rebased.older_versions,
        onto_disk_base: disk_base,
    })
}

/// The base hash of this instance's files for `theme_id` in the "older version" hold: they
/// are an older recorded base than the theme's newest, and no deploy is waiting for its
/// rebase (section 3.4, step 5). `None` in every other state. While a deploy waits, its
/// files are newer than anything this instance has (it may be an old image in a rolling
/// deploy), so the default stays the live revision and the waiting deploy. A theme with no
/// stored lineage is `None` too; the rebase then refuses it.
async fn older_disk_base(
    stored: &StoredThemes,
    theme_id: &str,
    local: &LocalThemes,
) -> Result<Option<String>, AdminError> {
    let Some(status) = stored.status(theme_id, local).await.refused()? else {
        return Ok(None);
    };
    Ok(match (status.lineage, status.local) {
        (Some(LineageStatus::Conflict), _) => None,
        (_, Some(LocalFiles::Older { base_hash })) => Some(base_hash),
        _ => None,
    })
}

/// Resolve conflicted files of the draft at `draft_version`: each keeps ours (the draft's
/// version) or takes theirs (the files'). A path that is not a conflict is a 400; a stale
/// version a 409. Answers the new version and the paths still to resolve.
pub async fn resolve_conflicts(
    state: &AppState,
    who: &AuthedUser,
    theme_id: &str,
    request: &ResolveConflicts,
) -> Result<ResolvedDto, AdminError> {
    let editor = editor(who)?;
    let resolutions = request
        .resolutions
        .iter()
        .map(|r| {
            let keep = match r.keep.as_str() {
                "ours" => Resolution::KeepOurs,
                "theirs" => Resolution::TakeTheirs,
                other => {
                    return Err(AdminError::BadRequest(format!(
                        "{}: keep is {other:?}; use \"ours\" or \"theirs\"",
                        r.path
                    ))
                    .on_field("keep"));
                }
            };
            Ok((r.path.clone(), keep))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let draft = stored(state)
        .resolve_conflicts(&editor, theme_id, request.draft_version, &resolutions)
        .await
        .refused()?;
    Ok(ResolvedDto {
        draft_version: draft.version,
        conflicts: conflict_paths(&draft)?,
    })
}

/// The paths `draft` still has to resolve.
pub(super) fn conflict_paths(draft: &Draft) -> Result<Vec<String>, AdminError> {
    Ok(draft
        .conflict_list()
        .refused()?
        .into_iter()
        .map(|c| c.path)
        .collect())
}
