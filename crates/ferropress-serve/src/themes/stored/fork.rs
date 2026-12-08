//! Forking (`docs/design/theme-editing.md`, section 3.7, and `theme-editing-history.md`,
//! sections 11.5 and 11.6): copy a revision of a theme (its live one unless another is
//! named), or the built-in's sources ([`builtin_files`]), into a new **store-owned** theme
//! with a new id and name.
//!
//! The fork's tree is the source's with `theme.toml` rewritten to the new id and name
//! ([`fork_manifest`](super::fork_manifest)). It starts a lineage of its own: revision 1, of
//! source `fork`, on no file base (`""`), recording the source in `forked_from_theme` and
//! [`ForkedFrom`]. Its theme options start empty, as they are stored per theme id: an id
//! that still holds options (left by a theme folder removed before it was ever stored) is
//! refused rather than handed to the fork. It never rebases, and exports against an empty
//! folder.
//!
//! A fork makes a revision live, so it goes through the validation gate first, with the
//! fork's tree as both sides: a finding the source already had warns, as it would on any
//! edit of the source, and only what the copy itself breaks (it must load under its new id)
//! blocks.

use ferropress_core::SETTING_TYPE;
use ferropress_core::entity::setting::theme_setting_prefix;
use ferropress_core::theme_editor::ThemeEditor;
use ferropress_core::value::{TypeName, Value};
use ferropress_render_form::DEFAULT_THEME;

use super::StoredThemes;
use super::error::{Result, StoredThemeError};
use super::fork_manifest::renamed_manifest;
use super::lineage::ForkedFrom;
use super::read::At;
use super::records::{Origin, Revision, Source, ThemeState};
use super::revisions::{NewLineage, RevisionMeta};
use super::status::LocalThemes;
use super::store_owned::check_new_theme_id;
use super::tree::Tree;
use crate::themes::builtin_files::{builtin_files, builtin_name};
use crate::themes::files::{MANIFEST, ThemeFiles};
use crate::themes::gate::{self, GateInput, GateReport, GateSite};

/// The longest display name a fork may take, in characters.
pub const MAX_THEME_NAME_CHARS: usize = 100;

/// What a fork copies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ForkSource<'a> {
    /// The built-in theme's sources, as this Ferropress version ships them.
    BuiltIn,
    /// A revision of a theme with a stored lineage: `revision`, or its live one if `None`.
    Revision {
        theme_id: &'a str,
        revision: Option<u64>,
    },
}

impl<'a> ForkSource<'a> {
    /// The source `fork_theme` names: the built-in's id is the built-in (which takes no
    /// revision: it has none), any other id a stored theme.
    pub fn named(theme_id: &'a str, revision: Option<u64>) -> Result<Self> {
        if theme_id == DEFAULT_THEME {
            return match revision {
                None => Ok(Self::BuiltIn),
                Some(n) => Err(StoredThemeError::invalid_path(
                    "revision",
                    format!(
                        "the built-in theme has no revisions (asked for r{n}): fork it without \
                         one"
                    ),
                )),
            };
        }
        Ok(Self::Revision { theme_id, revision })
    }
}

/// `fork_theme`'s arguments.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ForkRequest<'a> {
    pub source: ForkSource<'a>,
    /// The new theme's id, which must be free ([`check_new_theme_id`]).
    pub new_id: &'a str,
    /// The new theme's display name.
    pub name: &'a str,
}

/// A fork made: the new theme's lineage head, its revision 1, and the gate's report (its
/// warnings are for the caller to show).
#[derive(Debug, Clone, PartialEq)]
pub struct Forked {
    pub state: ThemeState,
    pub revision: Revision,
    pub report: GateReport,
}

/// The tree a fork copies, before its manifest is rewritten, and what r1 records of it.
struct Copied {
    files: ThemeFiles,
    from: ForkedFrom,
}

impl StoredThemes {
    /// Fork `request.source` into a new store-owned theme, as `editor` (module docs).
    /// `local` is this server's theme folders, whose ids a fork may not take; `site` is what
    /// the validation gate renders.
    ///
    /// Refused with `invalid_input` when the id is not free (field `new_id`) or the name is
    /// empty or too long (field `name`); with `not_found` when the source theme or revision
    /// does not exist, or the source theme is deleted; with `rejected` when the fork fails
    /// the gate; and with `conflict` when another writer took the id first. Nothing is
    /// written in any of these cases.
    pub async fn fork(
        &self,
        editor: &ThemeEditor,
        request: ForkRequest<'_>,
        local: &LocalThemes,
        site: &GateSite,
    ) -> Result<Forked> {
        let name = checked_name(request.name)?;
        let existing = self.state(request.new_id).await?;
        check_new_theme_id(request.new_id, "new_id", local, existing.as_ref())?;
        if self.has_theme_options(request.new_id).await? {
            return Err(StoredThemeError::InvalidInput {
                message: format!(
                    "theme options saved under the id {:?} remain from a theme that is gone; \
                     choose another id",
                    request.new_id
                ),
                field: Some("new_id".to_owned()),
                problems: Vec::new(),
            });
        }
        let copied = self.copy_source(request.source).await?;

        let mut files = copied.files.into_map();
        let manifest = files.get(MANIFEST).ok_or_else(|| {
            StoredThemeError::corrupt(format!(
                "{} r{} has no {MANIFEST}",
                copied.from.theme_id, copied.from.number
            ))
        })?;
        let manifest = renamed_manifest(manifest, request.new_id, &name)?;
        files.insert(MANIFEST.to_owned(), manifest);
        let files = ThemeFiles::new(files).map_err(StoredThemeError::corrupt)?;

        let input = GateInput {
            theme_id: request.new_id.to_owned(),
            live: files.clone(),
            draft: files.clone(),
        };
        let report = gate::validate(input, site).await;
        if !report.passed() {
            return Err(StoredThemeError::Rejected {
                message: format!(
                    "the fork of {} as {} failed validation",
                    copied.from.theme_id, request.new_id
                ),
                report: Box::new(report),
            });
        }

        let mut meta = RevisionMeta::by(editor, Source::Fork, "", &fork_message(&copied.from));
        meta.forked_from_theme = copied.from.theme_id.clone();
        meta.forked_from = Some(copied.from.to_json());
        let lineage = NewLineage {
            theme_id: request.new_id.to_owned(),
            origin: Origin::Store,
            name,
            meta,
            newest_built_at: None,
        };
        let (state, revision) = self.create_lineage(&lineage, &files).await?;
        Ok(Forked {
            state,
            revision,
            report,
        })
    }

    /// The tree `source` names, and what a fork of it records.
    async fn copy_source(&self, source: ForkSource<'_>) -> Result<Copied> {
        let version = env!("CARGO_PKG_VERSION").to_owned();
        match source {
            ForkSource::BuiltIn => {
                let files = builtin_files();
                Ok(Copied {
                    from: ForkedFrom {
                        theme_id: DEFAULT_THEME.to_owned(),
                        name: builtin_name(),
                        number: 0,
                        tree_hash: Tree::of_files(&files).hash(),
                        ferropress_version: version,
                    },
                    files,
                })
            }
            ForkSource::Revision { theme_id, revision } => {
                let state = self.writable_state(theme_id).await?;
                let number = revision.unwrap_or(state.live);
                let revision = self.revision(theme_id, number).await?;
                let files = self.files_at(theme_id, At::Revision(number)).await?;
                Ok(Copied {
                    from: ForkedFrom {
                        theme_id: theme_id.to_owned(),
                        name: state.name,
                        number,
                        tree_hash: revision.tree_hash,
                        ferropress_version: version,
                    },
                    files,
                })
            }
        }
    }

    /// Whether any theme option is stored under `theme_id` (`theme.<id>.*` settings). One
    /// scan of the small `Setting` table, made only by a fork.
    async fn has_theme_options(&self, theme_id: &str) -> Result<bool> {
        let prefix = theme_setting_prefix(theme_id);
        let settings = self.store.scan(&TypeName::from(SETTING_TYPE)).await?;
        Ok(settings.iter().any(
            |row| matches!(row.get("key"), Some(Value::String(key)) if key.starts_with(&prefix)),
        ))
    }
}

/// The fork's r1 message: "Forked from Big and Bold r12", or the built-in with its version.
fn fork_message(from: &ForkedFrom) -> String {
    if from.is_built_in() {
        format!(
            "Forked from {} (built-in, Ferropress {})",
            from.name, from.ferropress_version
        )
    } else {
        format!("Forked from {} r{}", from.name, from.number)
    }
}

/// `name` trimmed, refused when empty, too long, or holding a control character.
fn checked_name(name: &str) -> Result<String> {
    let name = name.trim();
    let refuse = |why: &str| Err(StoredThemeError::invalid_path("name", why.to_owned()));
    if name.is_empty() {
        return refuse("the new theme needs a name");
    }
    if name.chars().count() > MAX_THEME_NAME_CHARS {
        return refuse(&format!(
            "the name is longer than {MAX_THEME_NAME_CHARS} characters"
        ));
    }
    if name.chars().any(char::is_control) {
        return refuse("the name holds a control character (a line break or a tab, say)");
    }
    Ok(name.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_trimmed_and_checked() {
        assert_eq!(checked_name("  Big and Bold ").unwrap(), "Big and Bold");
        for bad in ["", "   ", "a\nb", &"x".repeat(MAX_THEME_NAME_CHARS + 1)] {
            match checked_name(bad) {
                Err(StoredThemeError::InvalidInput { field, .. }) => {
                    assert_eq!(field.as_deref(), Some("name"), "{bad:?}")
                }
                other => panic!("{bad:?}: {other:?}"),
            }
        }
    }

    #[test]
    fn the_built_in_takes_no_revision() {
        assert_eq!(
            ForkSource::named(DEFAULT_THEME, None).unwrap(),
            ForkSource::BuiltIn
        );
        assert!(ForkSource::named(DEFAULT_THEME, Some(1)).is_err());
        assert_eq!(
            ForkSource::named("bold", Some(3)).unwrap(),
            ForkSource::Revision {
                theme_id: "bold",
                revision: Some(3)
            }
        );
    }
}
