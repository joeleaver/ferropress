//! `list_themes`: every theme the site has, with where its lineage stands.

use std::collections::BTreeMap;

use ferropress_render_form::DEFAULT_THEME;
use ferropress_serve::themes::stored::{
    Draft, LineageStatus, LocalFiles, Origin, StoredThemes, ThemeState, ThemeStatus,
};

use super::super::wire::{BaseSummary, DraftRevertDto, DraftSummary, PendingSummary, ThemeSummary};
use super::{Refuse, editor, stored};
use crate::AppState;
use crate::admin::{AdminError, AuthedUser};

/// Every theme: the built-in, each theme this instance has registered (its folders, and
/// every theme with a stored lineage it serves), and every stored lineage (a store-owned
/// theme included, and a file theme whose folder this instance lacks), in id order with
/// the built-in first. Deleted themes are not listed.
pub async fn list_themes(
    state: &AppState,
    who: &AuthedUser,
) -> Result<Vec<ThemeSummary>, AdminError> {
    editor(who)?;
    let stored = stored(state);
    let local = state.local_themes.current();
    let active = state.theme.rendered_id();

    // id -> the name the registry shows, for every theme this instance has registered.
    let mut names: BTreeMap<String, String> = state
        .theme
        .choices()
        .into_iter()
        .filter(|c| state.theme.settings_of(&c.value).is_some())
        .map(|c| (c.value, c.label))
        .collect();
    let scan = stored.states().await.refused()?;
    for unreadable in &scan.unreadable {
        tracing::warn!(theme = %unreadable, "list_themes: a theme state row does not read");
    }
    let mut states: BTreeMap<String, ThemeState> = BTreeMap::new();
    for theme_state in scan.states {
        if theme_state.deleted_at.is_none() {
            names
                .entry(theme_state.theme_id.clone())
                .or_insert_with(|| theme_state.name.clone());
            states.insert(theme_state.theme_id.clone(), theme_state);
        }
    }

    let mut ids: Vec<&String> = names.keys().collect();
    ids.sort_by_key(|id| (id.as_str() != DEFAULT_THEME, id.as_str()));
    let mut out = Vec::with_capacity(ids.len());
    for id in ids {
        let name = names[id].clone();
        let summary = match states.get(id) {
            Some(theme_state) => {
                let status = stored.status(id, &local).await.refused()?;
                let mut summary =
                    summarize(&stored, theme_state, status, name, *id == active).await?;
                summary.this_server = state.theme.live_status(id).map(Into::into);
                summary
            }
            None => ThemeSummary {
                id: id.clone(),
                name,
                kind: if id == DEFAULT_THEME {
                    "built_in"
                } else {
                    "files"
                },
                active: *id == active,
                customized: false,
                live_revision: None,
                head: None,
                forked_from: None,
                base: None,
                pending_rebase: None,
                draft: None,
                runtime_failures: None,
                this_server: state.theme.live_status(id).map(Into::into),
            },
        };
        out.push(summary);
    }
    Ok(out)
}

/// One theme with a stored lineage.
async fn summarize(
    stored: &StoredThemes,
    theme_state: &ThemeState,
    status: Option<ThemeStatus>,
    name: String,
    active: bool,
) -> Result<ThemeSummary, AdminError> {
    let id = &theme_state.theme_id;
    let live = stored.revision(id, theme_state.live).await.refused()?;
    let base = match (theme_state.origin, &status) {
        (Origin::Files, Some(status)) => Some(base_summary(theme_state, &live.base_hash, status)),
        _ => None,
    };
    let pending_rebase = stored
        .pending_rebase(id)
        .await
        .refused()?
        .map(|pending| PendingSummary {
            conflicts: pending.conflicts().iter().map(|c| c.path.clone()).collect(),
            older_versions: pending.older_versions.clone(),
            onto: pending.onto,
        });
    let draft = match stored.draft(id).await.refused()? {
        Some(draft) => Some(draft_summary(&draft, &live.tree)?),
        None => None,
    };
    // A fork records its source on revision 1 (section 11.2).
    let first = if live.number == 1 {
        live.clone()
    } else {
        stored.revision(id, 1).await.refused()?
    };
    let forked_from = (!first.forked_from_theme.is_empty()).then_some(first.forked_from_theme);
    Ok(ThemeSummary {
        id: id.clone(),
        name,
        kind: match theme_state.origin {
            Origin::Files => "files",
            Origin::Store => "store",
        },
        active,
        customized: status.as_ref().is_some_and(|s| s.customized),
        live_revision: Some(theme_state.live),
        head: Some(theme_state.head),
        forked_from,
        base,
        pending_rebase,
        draft,
        runtime_failures: theme_state.runtime_failures.clone(),
        this_server: None,
    })
}

/// A file theme's base status, from its computed [`ThemeStatus`].
fn base_summary(theme_state: &ThemeState, live_base: &str, status: &ThemeStatus) -> BaseSummary {
    let lineage = match status.lineage {
        Some(LineageStatus::Conflict) => "conflict",
        Some(LineageStatus::Behind) => "behind",
        Some(LineageStatus::Current) | None => "current",
    };
    let (this_server, this_server_base, this_server_error) = match &status.local {
        Some(LocalFiles::Newest) => ("newest", Some(theme_state.newest_base.clone()), None),
        Some(LocalFiles::Older { base_hash }) => ("older", Some(base_hash.clone()), None),
        Some(LocalFiles::FailsToLoad { error }) => ("fails_to_load", None, Some(error.clone())),
        Some(LocalFiles::ShadowedByStore { .. }) | Some(LocalFiles::Missing) | None => {
            ("missing", None, None)
        }
    };
    BaseSummary {
        hash: live_base.to_owned(),
        newest: theme_state.newest_base.clone(),
        status: lineage,
        this_server,
        this_server_base,
        this_server_error,
    }
}

/// A draft, in brief: what it changes against the live tree, and what it still holds.
fn draft_summary(
    draft: &Draft,
    live: &ferropress_serve::themes::stored::Tree,
) -> Result<DraftSummary, AdminError> {
    Ok(DraftSummary {
        version: draft.version,
        from_revision: draft.from_revision,
        base: draft.from_base.clone(),
        changed_paths: draft.tree.changes_from(live).paths(),
        conflicts: super::draft::conflict_paths(draft)?,
        chosen_base: (!draft.chosen_base.is_empty()).then(|| draft.chosen_base.clone()),
        revert: draft.revert.as_ref().map(|r| DraftRevertDto {
            to: r.to,
            mode: r.mode.as_str(),
        }),
    })
}
