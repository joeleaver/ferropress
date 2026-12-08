//! History: the timeline, one revision with its files and audit rows, and a diff between any
//! two states.

use ferropress_core::theme_audit;
use ferropress_serve::themes::stored::{FileDiffBody, RevisionQuery, Side, Source};

use super::super::wire::{
    AuditEntry, BinaryDiff, DiffDto, FileDiffDto, PendingDeploy, RevisionDetail, RevisionFile,
    RevisionPage, TimelineTheme,
};
use super::{Refuse, StateRef, editor, rev, side_alone, stored, token_names};
use crate::AppState;
use crate::admin::{AdminError, AuthedUser};

/// The timeline's default page size, and the most one page may hold.
pub const DEFAULT_LIMIT: usize = 20;
pub const MAX_LIMIT: usize = 200;

/// A page of theme `theme_id`'s timeline (`list_theme_revisions`): newest first, at most
/// `limit` (default 20, at most 200) revisions numbered below `before`, only those of
/// `source` if given; with the theme's live and head, and a deploy waiting for its rebase.
/// A deleted theme's timeline stays readable, marked with when it was deleted.
pub async fn list_revisions(
    state: &AppState,
    who: &AuthedUser,
    theme_id: &str,
    limit: Option<usize>,
    before: Option<u64>,
    source: Option<&str>,
) -> Result<RevisionPage, AdminError> {
    editor(who)?;
    let limit = match limit {
        None => DEFAULT_LIMIT,
        Some(n) if (1..=MAX_LIMIT).contains(&n) => n,
        Some(n) => {
            return Err(AdminError::BadRequest(format!(
                "limit is {n}; a page holds 1 to {MAX_LIMIT} revisions"
            ))
            .on_field("limit"));
        }
    };
    let source = match source {
        None => None,
        Some(raw) => Some(Source::parse(raw).ok_or_else(|| {
            AdminError::BadRequest(format!(
                "source is {raw:?}; use deploy, admin, mcp, revert, fork or import"
            ))
            .on_field("source")
        })?),
    };
    let stored = stored(state);
    let theme_state = stored.state(theme_id).await.refused()?.ok_or_else(|| {
        AdminError::NotFoundBecause(format!("theme {theme_id} has no stored revisions"))
    })?;
    let revisions = stored
        .list_revisions(
            theme_id,
            RevisionQuery {
                limit,
                before,
                source,
            },
        )
        .await
        .refused()?;
    let pending_deploy = stored
        .pending_rebase(theme_id)
        .await
        .refused()?
        .map(|pending| PendingDeploy {
            conflicts: pending.conflicts().iter().map(|c| c.path.clone()).collect(),
            onto: pending.onto,
        });
    // Collected first: a borrowing iterator held across the await would not be `Send`.
    let tokens: Vec<_> = revisions.iter().filter_map(|r| r.token()).collect();
    let names = token_names(state, tokens).await?;
    Ok(RevisionPage {
        theme: TimelineTheme {
            id: theme_state.theme_id,
            name: theme_state.name,
            live: theme_state.live,
            head: theme_state.head,
            deleted_at: theme_state.deleted_at,
        },
        pending_deploy,
        revisions: revisions.iter().map(|r| rev(r, &names)).collect(),
    })
}

/// Revision `number` of theme `theme_id` (`get_theme_revision`): its record, its files, and
/// the audit rows tied to it (its publish or revert, and the draft changes it published).
pub async fn get_revision(
    state: &AppState,
    who: &AuthedUser,
    theme_id: &str,
    number: u64,
) -> Result<RevisionDetail, AdminError> {
    editor(who)?;
    let revision = stored(state).revision(theme_id, number).await.refused()?;
    let rows: Vec<_> = theme_audit::list(state.store.as_ref(), theme_id)
        .await?
        .into_iter()
        .filter(|row| row.revision == number)
        .collect();
    let tokens: Vec<_> = revision
        .token()
        .into_iter()
        .chain(rows.iter().filter_map(|r| r.via_token.clone()))
        .collect();
    let names = token_names(state, tokens).await?;
    let audit = rows
        .into_iter()
        .map(|row| AuditEntry {
            author: row.author_name,
            via_token: row.via_token.map(|t| super::token_dto(t, &names)),
            action: row.action.map(|a| a.as_str()),
            paths: row.paths,
            at: row.at,
        })
        .collect();
    let files = revision
        .tree
        .iter()
        .map(|(path, entry)| RevisionFile {
            path: path.to_owned(),
            size: entry.size,
            sha256: entry.sha256.clone(),
        })
        .collect();
    Ok(RevisionDetail {
        rev: rev(&revision, &names),
        files,
        audit,
    })
}

/// The diff of theme `theme_id` from `from` to `to` (`diff_theme`): every changed path, a
/// git-style unified diff for a text file, sizes and hashes otherwise. `base` on one side is
/// the base the other side sits on; on both sides it names one base, so nothing differs.
/// Either side may be another theme's revision (`<theme>@<number>`, `<theme>@live`), so a
/// fork compares with the revision it came from or with that theme today.
pub async fn diff(
    state: &AppState,
    who: &AuthedUser,
    theme_id: &str,
    from: &str,
    to: &str,
) -> Result<DiffDto, AdminError> {
    editor(who)?;
    let (from_theme, from) = StateRef::parse_across(from, "from")?;
    let (to_theme, to) = StateRef::parse_across(to, "to")?;
    let from_theme = from_theme.as_deref().unwrap_or(theme_id);
    let to_theme = to_theme.as_deref().unwrap_or(theme_id);
    let stored = stored(state);
    // When both sides name other themes the path's theme is in neither, so it is checked
    // here; otherwise reading a side checks it.
    if from_theme != theme_id
        && to_theme != theme_id
        && stored.state(theme_id).await.refused()?.is_none()
    {
        return Err(AdminError::NotFoundBecause(format!(
            "theme {theme_id} has no stored revisions"
        )));
    }
    // `base` alone takes no theme: on one side it is the base the other side sits on, in
    // that side's theme (`from=base&to=bold@3` is bold's base).
    let (from, to) = match (from.at(), to.at()) {
        (Some(f), Some(t)) => ((from_theme, Side::Tree(f)), (to_theme, Side::Tree(t))),
        (None, Some(t)) => ((to_theme, Side::BaseOf(t)), (to_theme, Side::Tree(t))),
        (Some(f), None) => ((from_theme, Side::Tree(f)), (from_theme, Side::BaseOf(f))),
        (None, None) => {
            // `base` on both sides names the one base: nothing differs.
            let side = side_alone(&stored, theme_id, StateRef::Base).await?;
            ((theme_id, side), (theme_id, side))
        }
    };
    let diff = stored.diff_across(from, to).await.refused()?;
    Ok(DiffDto {
        files: diff
            .files
            .into_iter()
            .map(|file| {
                let status = file.status.as_str();
                match file.body {
                    FileDiffBody::Patch(patch) => FileDiffDto::Text {
                        path: file.path,
                        status,
                        patch,
                    },
                    FileDiffBody::Binary {
                        old_size,
                        new_size,
                        old_sha256,
                        new_sha256,
                    } => FileDiffDto::Binary {
                        path: file.path,
                        status,
                        binary: BinaryDiff {
                            old_size,
                            new_size,
                            old_sha256,
                            new_sha256,
                        },
                    },
                }
            })
            .collect(),
    })
}
