//! Importing a theme from a zip archive (`docs/design/theme-editing.md`, sections 3.2 and 9,
//! P3; `docs/design/theme-editing-history.md`, section 11.1): the archive's theme folder
//! becomes a new **store-owned** theme, whose revision 1 has source `import`.
//!
//! In order, and nothing is stored until the last step:
//! 1. the archive is read into a theme tree, refusing hostile archives
//!    ([`crate::themes::archive::unpack_theme`]);
//! 2. the whole validation gate runs on the tree as a new theme
//!    ([`gate::validate_new`]): every limit, the manifest, compile, smoke renders, the
//!    contract checks (each finding blocks, since there is no live tree to inherit it from)
//!    and renders of this site's own pages;
//! 3. the id the tree's `theme.toml` declares must be free ([`check_new_theme_id`]), and
//!    hold no theme options left by a theme that is gone, as for a fork
//!    ([`StoredThemes::check_no_leftover_options`]);
//! 4. the theme's lineage starts with revision 1 ([`StoredThemes::create_lineage`]), its
//!    `ThemeState` unique on the id, so two imports racing for one id cannot both land.
//!
//! The new theme is not activated: like any theme it goes live on the site only when
//! someone picks it in the settings.

use ferropress_core::theme_editor::ThemeEditor;

use super::error::{Result, StoredThemeError};
use super::records::{Origin, Source, ThemeState};
use super::revisions::{NewLineage, RevisionMeta};
use super::status::LocalThemes;
use super::store_owned::check_new_theme_id;
use super::{Revision, StoredThemes};
use crate::themes::archive::{ArchiveRefusal, unpack_theme};
use crate::themes::files::MANIFEST;
use crate::themes::gate::{self, GateReport, GateSite};

/// A theme imported from an archive.
#[derive(Debug, Clone, PartialEq)]
pub struct Imported {
    pub state: ThemeState,
    /// Revision 1, of source `import`.
    pub revision: Revision,
    /// The gate's report: it passed, and its warnings are for the caller to show.
    pub report: GateReport,
    /// The archive's top folder that held the theme, when it was nested in one.
    pub folder: Option<String>,
    /// The archive's files that are not part of a theme tree, ignored.
    pub ignored: Vec<String>,
}

impl StoredThemes {
    /// Import `archive`, a zip of a theme folder, as a new store-owned theme, as `editor`
    /// (module docs). `local` is this server's folder scan, whose ids the new theme may not
    /// take; `site` is what the gate renders the site's pages with. `message` is the first
    /// revision's message, "Imported from a zip archive" when empty.
    ///
    /// Refused with `invalid_input` for an archive that cannot be read safely (its
    /// `problems` name each path), with [`StoredThemeError::Rejected`] when the gate fails,
    /// with `invalid_input` on field `theme.toml` when the id is taken or still holds theme
    /// options, and with `conflict`
    /// when another writer created a theme with that id first.
    pub async fn import(
        &self,
        editor: &ThemeEditor,
        archive: Vec<u8>,
        message: &str,
        local: &LocalThemes,
        site: &GateSite,
    ) -> Result<Imported> {
        // Inflating up to the theme limits is CPU work: keep it off the async workers.
        let unpacked = tokio::task::spawn_blocking(move || unpack_theme(&archive))
            .await
            .unwrap_or_else(|e| std::panic::resume_unwind(e.into_panic()))
            .map_err(refused_archive)?;

        let checked = gate::validate_new(unpacked.files.clone(), site).await;
        let identity = match checked.identity {
            Some(identity) if checked.report.passed() => identity,
            _ => {
                return Err(StoredThemeError::Rejected {
                    message: "the imported theme failed validation".to_owned(),
                    report: Box::new(checked.report),
                });
            }
        };
        let existing = self.state(&identity.id).await?;
        check_new_theme_id(&identity.id, MANIFEST, local, existing.as_ref())?;
        self.check_no_leftover_options(&identity.id, MANIFEST)
            .await?;

        let message = if message.trim().is_empty() {
            "Imported from a zip archive"
        } else {
            message
        };
        let lineage = NewLineage {
            theme_id: identity.id.clone(),
            origin: Origin::Store,
            name: identity.name,
            // A store-owned theme sits on no file base.
            meta: RevisionMeta::by(editor, Source::Import, "", message),
            newest_built_at: None,
        };
        let (state, revision) = self.create_lineage(&lineage, &unpacked.files).await?;
        Ok(Imported {
            state,
            revision,
            report: checked.report,
            folder: unpacked.folder,
            ignored: unpacked.ignored,
        })
    }
}

/// An archive refusal as the service's error.
fn refused_archive(refusal: ArchiveRefusal) -> StoredThemeError {
    StoredThemeError::InvalidInput {
        message: refusal.message,
        field: Some("archive".to_owned()),
        problems: refusal.problems,
    }
}
