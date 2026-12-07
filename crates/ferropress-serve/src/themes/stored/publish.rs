//! Publishing the draft (`docs/design/theme-editing.md`, section 4.1): validate it, then,
//! in one guarded transaction, write it as the next revision, move `live` to it, and clear
//! it.

use std::collections::BTreeMap;

use ferropress_core::theme_editor::ThemeEditor;

use super::blobs::load_tree;
use super::draft::{gone, stale};
use super::error::{Result, StoredThemeError};
use super::records::Source;
use super::revisions::{RevisionMeta, StateChange};
use super::{Revision, StoredThemes};
use crate::themes::gate::{self, GateInput, GateReport, GateSite};

/// A published revision, with the gate's report: it passed, and its warnings (which did not
/// block) are for the caller to show (section 4.2).
#[derive(Debug, Clone, PartialEq)]
pub struct Published {
    pub revision: Revision,
    pub report: GateReport,
}

impl StoredThemes {
    /// Publish the theme's draft at `draft_version` as its next revision, as `editor`.
    ///
    /// Refused with `conflict` (nothing written) when the draft is not at `draft_version`,
    /// when `live` moved since the draft started (another publish, a revert, a deploy), or
    /// when the draft does not sit on the newest file base (a deploy's rebase is pending),
    /// except for a draft whose older base a person chose, which publishes onto that base
    /// and makes it the newest, provided the newest base is still the one they chose
    /// against. In every case the draft is brought up to date and published again.
    ///
    /// Refused with `invalid_input` when the draft still holds conflicts, when it would
    /// publish exactly the live tree on the live base (there is nothing to publish; the
    /// draft is kept, to discard or edit), or when a file's stored bytes are missing.
    ///
    /// The validation gate ([`gate::validate`]) then runs on the draft against the live
    /// tree, rendering `site`'s own pages. If it reports an error, the publish is refused
    /// with [`StoredThemeError::Rejected`], carrying the report, and nothing is written.
    ///
    /// The revision's source is the channel of the editor's credential (`admin` for the
    /// session, `mcp` for a token), or `revert` when the draft holds a revert to resolve
    /// (section 11.4), whose message defaults to "Reverted to r*N*". The revision's author
    /// link and its `ThemeChange` audit row commit with it, and the draft's own audit rows
    /// are tied to its number.
    pub async fn publish(
        &self,
        editor: &ThemeEditor,
        theme_id: &str,
        draft_version: u64,
        message: &str,
        site: &GateSite,
    ) -> Result<Published> {
        let state = self.writable_state(theme_id).await?;
        let draft = self
            .draft(theme_id)
            .await?
            .ok_or_else(|| gone(theme_id, draft_version))?;
        if draft.version != draft_version {
            return Err(stale(theme_id, draft_version, draft.version));
        }
        if draft.has_conflicts() {
            return Err(StoredThemeError::invalid(format!(
                "the draft of {theme_id} still has conflicts to resolve"
            )));
        }
        if draft.from_revision != state.live {
            return Err(StoredThemeError::Conflict(format!(
                "{theme_id} is live at r{} but the draft started from r{}; bring the draft up \
                 to date (rebase) and publish again",
                state.live, draft.from_revision
            )));
        }
        let chosen = !draft.chosen_base.is_empty();
        if chosen && draft.newest_at_choice != state.newest_base {
            return Err(StoredThemeError::Conflict(format!(
                "newer files were deployed for {theme_id} after the draft's files were chosen; \
                 choose again"
            )));
        }
        if !chosen && draft.from_base != state.newest_base {
            return Err(StoredThemeError::Conflict(format!(
                "newer files were deployed for {theme_id} since the draft started; bring the \
                 draft up to date (rebase) and publish again"
            )));
        }
        let base = draft.publish_base().to_owned();
        let live = self.revision(theme_id, state.live).await?;
        if draft.tree == live.tree && base == live.base_hash {
            return Err(StoredThemeError::invalid(format!(
                "the draft of {theme_id} is identical to live r{}: there is nothing to publish",
                live.number
            )));
        }

        let input = GateInput {
            theme_id: theme_id.to_owned(),
            live: load_tree(self.blobs.as_ref(), &live.tree).await?,
            draft: load_tree(self.blobs.as_ref(), &draft.tree).await?,
        };
        let report = gate::validate(input, site).await;
        if !report.passed() {
            return Err(StoredThemeError::Rejected {
                message: format!("the draft of {theme_id} failed validation"),
                report: Box::new(report),
            });
        }

        let source = Source::of(&editor.actor().credential);
        let mut meta = RevisionMeta::by(editor, source, &base, message);
        if let Some(revert) = draft.revert {
            meta.source = Source::Revert;
            meta.reverted_to = revert.to;
            meta.revert_mode = Some(revert.mode);
            if meta.message.is_empty() {
                meta.message = format!("Reverted to r{}", revert.to);
            }
        }
        let change = StateChange {
            newest_base: chosen.then(|| base.clone()),
            clear_pending_rebase: true,
        };
        let revision = self
            .commit_revision(
                &state,
                draft.tree.clone(),
                meta,
                change,
                Some(&draft),
                &BTreeMap::new(),
            )
            .await?;
        Ok(Published { revision, report })
    }
}
