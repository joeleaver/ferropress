//! The validation gate on demand, publishing the draft, and reverting to a revision.

use ferropress_serve::themes::gate::{self, GateInput, Severity};
use ferropress_serve::themes::stored::{At, Published, RevertMode, RevertRequest, Reverted};

use super::super::wire::{PublishDraft, PublishedRev, RevertDto, RevertTo, Validation};
use super::{
    Refuse, StateRef, conflict_dto, editor, gate_site, rev, side_alone, stored, token_names,
};
use crate::AppState;
use crate::admin::{AdminError, AuthedUser};

/// Run the validation gate on theme `theme_id` as of `from` (default `draft`;
/// `validate_theme`), against the live tree, rendering this site's own pages. Changes
/// nothing. A failing tree is still a 200: `ok` is false and `problems` says why.
pub async fn validate(
    state: &AppState,
    who: &AuthedUser,
    theme_id: &str,
    from: Option<&str>,
) -> Result<Validation, AdminError> {
    editor(who)?;
    let from = match from {
        Some(raw) => StateRef::parse(raw, "from")?,
        None => StateRef::Draft,
    };
    let stored = stored(state);
    let side = side_alone(&stored, theme_id, from).await?;
    let draft = stored.files_on(theme_id, side).await.refused()?;
    let live = stored.files_at(theme_id, At::Live).await.refused()?;
    let site = gate_site(state).await?;
    let report = gate::validate(
        GateInput {
            theme_id: theme_id.to_owned(),
            live,
            draft,
        },
        &site,
    )
    .await;
    Ok(Validation {
        ok: report.passed(),
        problems: report.issues().map(|(_, issue)| issue.clone()).collect(),
        pages_rendered: report.sampled_pages.into_iter().map(|p| p.url).collect(),
    })
}

/// Validate and publish theme `theme_id`'s draft at `draft_version` as its next revision
/// (`publish_theme`). A failing gate is a 400 with the gate's `problems`; a stale draft, a
/// live revision that moved under it, or a pending deploy rebase a 409 (rebase the draft and
/// publish again). Answers the revision with the gate's warnings.
pub async fn publish(
    state: &AppState,
    who: &AuthedUser,
    theme_id: &str,
    request: &PublishDraft,
) -> Result<PublishedRev, AdminError> {
    let editor = editor(who)?;
    let site = gate_site(state).await?;
    let published = stored(state)
        .publish(
            &editor,
            theme_id,
            request.draft_version,
            &request.message,
            &site,
        )
        .await
        .refused()?;
    published_rev(state, published).await
}

/// Revert theme `theme_id` to revision `to` (`revert_theme`): published as the next revision
/// through the gate, or put into the draft (`into_draft`, or an `edits_only` revert whose
/// rebase conflicted). `mode` (`edits_only` or `exact`) is required when that revision's
/// file base is not the newest: the 400 names both bases and what moved them.
pub async fn revert(
    state: &AppState,
    who: &AuthedUser,
    theme_id: &str,
    request: &RevertTo,
) -> Result<RevertDto, AdminError> {
    let editor = editor(who)?;
    let mode = match request.mode.as_deref() {
        None => None,
        Some(raw) => Some(RevertMode::parse(raw).ok_or_else(|| {
            AdminError::BadRequest(format!("mode is {raw:?}; use \"edits_only\" or \"exact\""))
                .on_field("mode")
        })?),
    };
    let site = gate_site(state).await?;
    let reverted = stored(state)
        .revert(
            &editor,
            theme_id,
            RevertRequest {
                to: request.to,
                mode,
                message: request.message.as_deref().unwrap_or(""),
                into_draft: request.into_draft,
            },
            &site,
        )
        .await
        .refused()?;
    Ok(match reverted {
        Reverted::Published(published) => {
            RevertDto::Published(Box::new(published_rev(state, *published).await?))
        }
        Reverted::IntoDraft { draft, conflicts } => RevertDto::IntoDraft {
            draft_version: draft.version,
            conflicts: conflicts.iter().map(conflict_dto).collect(),
        },
    })
}

/// A revision just made, with the gate's warnings.
async fn published_rev(state: &AppState, published: Published) -> Result<PublishedRev, AdminError> {
    let names = token_names(state, published.revision.token()).await?;
    Ok(PublishedRev {
        rev: rev(&published.revision, &names),
        warnings: published
            .report
            .issues()
            .filter(|(_, issue)| issue.severity == Severity::Warning)
            .map(|(_, issue)| issue.clone())
            .collect(),
    })
}
