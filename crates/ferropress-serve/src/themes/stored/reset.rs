//! Reset (`docs/design/theme-editing.md`, sections 3.5 and 4.1): put the file base's
//! version of chosen files, or of all of them, into the draft. It changes only the draft;
//! the publish that follows is the revision (`docs/design/theme-editing-history.md`,
//! section 11.5).

use std::collections::BTreeSet;

use ferropress_core::theme_audit::ThemeAction;
use ferropress_core::theme_editor::ThemeEditor;

use super::StoredThemes;
use super::error::{Result, StoredThemeError};
use super::limits::{check_path, check_tree, check_write_count};
use super::merge::conflicts_from_json;
use super::read::At;
use super::records::{Draft, ThemeState};

impl StoredThemes {
    /// Reset `paths` of the theme's draft (all of them if `None`) to the file base the
    /// draft sits on, as `editor`: a path the base has takes the base's bytes, one it lacks
    /// is removed. `draft_version` follows [`write_files`](Self::write_files): 0 starts a
    /// draft from live (sitting on live's base), any other must be the current version.
    ///
    /// Refused with `invalid_input` for a store-owned theme (it has no file base), for a
    /// path neither the draft nor the base has, or one named twice. Refused with `conflict`
    /// if the draft moved, or now sits on another base. Resetting a conflicted file
    /// resolves its conflict with the base's version, as writing it would (resetting all of
    /// them resolves every conflict). The `reset` audit row names the paths whose bytes
    /// changed. A reset that would change nothing (no bytes, no conflict) is refused with
    /// `invalid_input`, and writes no version or audit row.
    pub async fn reset_files(
        &self,
        editor: &ThemeEditor,
        theme_id: &str,
        draft_version: u64,
        paths: Option<&[String]>,
    ) -> Result<Draft> {
        if let Some(paths) = paths {
            check_write_count(paths.len())?;
            let mut seen = BTreeSet::new();
            for path in paths {
                check_path(path)?;
                if !seen.insert(path.as_str()) {
                    return Err(StoredThemeError::invalid_path(
                        path,
                        format!("{path} is named twice in one reset"),
                    ));
                }
            }
        }
        let at = if draft_version == 0 {
            At::Live
        } else {
            At::Draft
        };
        let base_hash = self.base_hash_at(theme_id, at).await?;
        if base_hash.is_empty() {
            return Err(StoredThemeError::invalid(format!(
                "{theme_id} is a store-owned theme: it has no file base to reset to"
            )));
        }
        let base = self.base_tree(theme_id, &base_hash).await?;
        let (base, base_hash) = (&base, base_hash.as_str());
        let edit = |_: &ThemeState, draft: &mut Draft| {
            if draft.publish_base() != base_hash {
                return Err(StoredThemeError::Conflict(format!(
                    "the draft of {theme_id} now sits on another file base; re-read it and \
                     reset again"
                )));
            }
            let before = draft.tree.clone();
            match paths {
                None => draft.tree = base.clone(),
                Some(paths) => {
                    for path in paths {
                        match base.get(path) {
                            Some(entry) => draft.tree.insert(path.clone(), entry.clone()),
                            None if draft.tree.remove(path).is_some() => {}
                            None => {
                                return Err(StoredThemeError::invalid_path(
                                    path,
                                    format!("{path} is neither in the draft nor in its base"),
                                ));
                            }
                        }
                    }
                }
            }
            check_tree(&draft.tree)?;
            let held = conflicts_from_json(draft.conflicts.as_ref())?;
            let settled: Vec<String> = match paths {
                Some(paths) => paths.to_vec(),
                // Resetting everything settles every conflict, open or resolved.
                None => held
                    .iter()
                    .map(|c| c.path.clone())
                    .chain(draft.resolutions.iter().map(|r| r.path.clone()))
                    .collect(),
            };
            let changed = draft.tree.changes_from(&before).paths();
            let resolves = held.iter().any(|c| settled.contains(&c.path));
            if changed.is_empty() && !resolves {
                return Err(StoredThemeError::invalid(format!(
                    "the draft of {theme_id} already has its base's version of every file \
                     named: there is nothing to reset"
                )));
            }
            draft.settle_written(settled.iter().map(String::as_str))?;
            Ok(vec![(ThemeAction::Reset, changed)])
        };
        self.edit_draft(
            editor,
            theme_id,
            draft_version,
            "reset the draft",
            &Default::default(),
            edit,
        )
        .await
    }
}
