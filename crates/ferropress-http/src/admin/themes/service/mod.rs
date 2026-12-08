//! The theme-editing service (`docs/design/theme-editing-surface.md`, section 7): the one
//! layer the admin routes and the MCP tools call, each with the caller's [`AuthedUser`].
//!
//! Every function first authorizes the caller with [`AuthedUser::theme_editor`] (403 unless
//! their role holds `ManageThemes`, whether they came by session or token), then calls the
//! stored-theme service ([`StoredThemes`]) and shapes its answer for the wire ([`super::wire`]).
//! The stored service's errors map onto the admin's ([`refusal`]): `not_found` is a 404 with
//! its message, `conflict` a 409, `invalid_input` a 400 with its `field` and `problems`, and
//! a gate refusal a 400 whose `problems` are the gate's errors and warnings.
//!
//! **States.** `from` and `to` name a state of the theme ([`StateRef`]): `live`, `draft`,
//! `base`, or a revision number. `base` is the file base of the other side of a diff (the
//! base a revision was published on, or the base a draft would publish onto); on its own (a
//! file list, a file, a validation) it is the base the theme's working state sits on: the
//! draft's when there is one, else the live revision's. A diff also takes another theme's
//! revision, `<theme>@<number>` (or `<theme>@live`), to compare a fork with the theme it came
//! from ([`StateRef::parse_across`]); every other read names a state of its own theme.

use std::collections::HashMap;

use ferropress_core::actor::TokenRef;
use ferropress_core::theme_editor::ThemeEditor;
use ferropress_core::value::{ObjectId, TypeName, Value};
use ferropress_core::{API_TOKEN_TYPE, CoreError};
use ferropress_serve::themes::gate::{GateSite, Issue};
use ferropress_serve::themes::stored::{
    At, Changes, FileConflict, Revision, Side, StoredThemeError, StoredThemes,
};

use super::super::{AdminError, AuthedUser};
use super::wire::{ChangesDto, ConflictDto, Rev, TokenDto};
use crate::AppState;

mod archive;
mod builtin;
mod conflicts;
mod delete;
mod draft;
mod encoding;
mod export;
mod files;
mod history;
mod lineage;
mod list;
pub mod preview;
mod publish;

pub use self::archive::{export_zip, import, parse_scope, zip_dto};
pub use self::conflicts::conflicts;
pub use self::delete::{delete_theme, deleted_themes, restore_theme};
pub use self::draft::{discard_draft, rebase, reset_files, resolve_conflicts, write_files};
pub use self::export::export;
pub use self::files::{list_files, read_file};
pub use self::history::{diff, get_revision, list_revisions};
pub use self::lineage::{fork, lineage};
pub use self::list::list_themes;
pub use self::preview::preview_theme;
pub use self::publish::{publish, revert, validate};

/// The caller as a theme editor, or 403 (module docs).
fn editor(who: &AuthedUser) -> Result<ThemeEditor, AdminError> {
    who.theme_editor()
}

/// The stored-theme service over this site's store and blobs.
fn stored(state: &AppState) -> StoredThemes {
    StoredThemes::new(state.store.clone(), state.blobs.clone())
}

/// What the validation gate renders the site's own pages with: this instance's live
/// chrome, plugin blocks and stored theme options, as the public site renders them.
pub(crate) async fn gate_site(state: &AppState) -> Result<GateSite, AdminError> {
    let theme_values = ferropress_serve::load_theme_values(&state.store).await?;
    Ok(GateSite {
        store: state.store.clone(),
        custom: state.custom.clone(),
        chrome: state.chrome(),
        theme_values,
    })
}

/// A stored-theme error as the admin's (module docs).
pub(crate) fn refusal(error: StoredThemeError) -> AdminError {
    match error {
        StoredThemeError::NotFound(m) => AdminError::NotFoundBecause(m),
        StoredThemeError::Conflict(m) => AdminError::Conflict(m),
        StoredThemeError::InvalidInput {
            message,
            field,
            problems,
        } => {
            let error = AdminError::BadRequest(message).with_problems(problems);
            match field {
                Some(field) => error.on_field(field),
                None => error,
            }
        }
        StoredThemeError::Rejected { message, report } => AdminError::BadRequest(message)
            .with_problems(report.issues().map(|(_, issue)| issue.clone()).collect()),
        StoredThemeError::Store(e) => AdminError::from(e),
    }
}

/// `?` for a stored-theme result.
trait Refuse<T> {
    fn refused(self) -> Result<T, AdminError>;
}

impl<T> Refuse<T> for Result<T, StoredThemeError> {
    fn refused(self) -> Result<T, AdminError> {
        self.map_err(refusal)
    }
}

/// A state of a theme, as `from` and `to` name it (module docs).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StateRef {
    Base,
    Live,
    Draft,
    Revision(u64),
}

impl StateRef {
    /// Parse `raw`, the value of request field `field`.
    pub fn parse(raw: &str, field: &'static str) -> Result<Self, AdminError> {
        let raw = raw.trim();
        let invalid = |message: String| AdminError::BadRequest(message).on_field(field);
        match raw {
            "base" => Ok(Self::Base),
            "live" => Ok(Self::Live),
            "draft" => Ok(Self::Draft),
            _ if raw.contains('@') => Err(invalid(format!(
                "{raw:?} names another theme's revision, which only a diff compares with; \
                 name a state of this theme"
            ))),
            _ => match raw.strip_prefix('r').unwrap_or(raw).parse::<u64>() {
                Ok(n) if n > 0 => Ok(Self::Revision(n)),
                _ => Err(invalid(format!(
                    "{raw:?} is not a state: use base, live, draft or a revision number"
                ))),
            },
        }
    }

    /// Parse `raw`, a side of a diff: a state of this theme as [`parse`](Self::parse) takes
    /// it, or another theme's revision, `<theme>@<number>` (`r<number>` too) or
    /// `<theme>@live`, answered with that theme's id. `base` and `draft` name only this
    /// theme's.
    pub fn parse_across(
        raw: &str,
        field: &'static str,
    ) -> Result<(Option<String>, Self), AdminError> {
        let raw = raw.trim();
        let Some((theme, state)) = raw.split_once('@') else {
            return Ok((None, Self::parse(raw, field)?));
        };
        let invalid = |message: String| AdminError::BadRequest(message).on_field(field);
        let theme = theme.trim();
        if !ferropress_core::entity::is_valid_plugin_id(theme) {
            return Err(invalid(format!(
                "{raw:?} does not name a theme before the '@': use <theme>@<number>"
            )));
        }
        match Self::parse(state, field) {
            Ok(state @ (Self::Revision(_) | Self::Live)) => Ok((Some(theme.to_owned()), state)),
            _ => Err(invalid(format!(
                "{raw:?} is not another theme's revision: use <theme>@<number> or <theme>@live"
            ))),
        }
    }

    /// The tree this names, when it names a tree (not `base`).
    fn at(self) -> Option<At> {
        match self {
            Self::Base => None,
            Self::Live => Some(At::Live),
            Self::Draft => Some(At::Draft),
            Self::Revision(n) => Some(At::Revision(n)),
        }
    }
}

/// `state`, read on its own: `base` is the base of the draft if the theme has one, else of
/// the live revision (module docs).
async fn side_alone(
    stored: &StoredThemes,
    theme_id: &str,
    state: StateRef,
) -> Result<Side, AdminError> {
    Ok(match state.at() {
        Some(at) => Side::Tree(at),
        None => match stored.draft(theme_id).await.refused()? {
            Some(_) => Side::BaseOf(At::Draft),
            None => Side::BaseOf(At::Live),
        },
    })
}

/// A revision as the wire shows it, with the names of the tokens `tokens` knows.
fn rev(revision: &Revision, tokens: &HashMap<ObjectId, String>) -> Rev {
    Rev {
        number: revision.number,
        parent: revision.parent,
        source: revision.source.as_str(),
        message: revision.message.clone(),
        author: (!revision.author_name.is_empty()).then(|| revision.author_name.clone()),
        via_token: revision.token().map(|t| token_dto(t, tokens)),
        created_at: revision.created_at,
        base_hash: revision.base_hash.clone(),
        tree_hash: revision.tree_hash.clone(),
        changes: changes_dto(&revision.changes),
        reverted_to: (revision.reverted_to > 0).then_some(revision.reverted_to),
        revert_mode: revision.revert_mode.map(|m| m.as_str()),
        deploy: revision.deploy.clone(),
        forked_from: revision.forked_from.clone(),
    }
}

fn changes_dto(changes: &Changes) -> ChangesDto {
    ChangesDto {
        added: changes.added.clone(),
        modified: changes.modified.clone(),
        deleted: changes.deleted.clone(),
    }
}

fn token_dto(token: TokenRef, names: &HashMap<ObjectId, String>) -> TokenDto {
    TokenDto {
        id: token.id.0,
        name: names.get(&token.id).cloned(),
        hint: token.hint,
    }
}

/// The names of the tokens `tokens` names that still exist (a revoked token's row is gone).
async fn token_names(
    state: &AppState,
    tokens: impl IntoIterator<Item = TokenRef>,
) -> Result<HashMap<ObjectId, String>, AdminError> {
    let type_name = TypeName::from(API_TOKEN_TYPE);
    let mut names = HashMap::new();
    for token in tokens {
        if names.contains_key(&token.id) {
            continue;
        }
        match state.store.get(&type_name, token.id).await {
            Ok(row) => {
                if let Some(Value::String(name)) = row.fields.get("name") {
                    names.insert(token.id, name.clone());
                }
            }
            Err(CoreError::NotFound { .. }) => {}
            Err(e) => return Err(AdminError::Internal(e)),
        }
    }
    Ok(names)
}

/// A conflicted file as the wire shows it.
fn conflict_dto(conflict: &FileConflict) -> ConflictDto {
    let sha = |e: &Option<ferropress_serve::themes::stored::TreeEntry>| {
        e.as_ref().map(|e| e.sha256.clone())
    };
    ConflictDto {
        path: conflict.path.clone(),
        base_sha256: sha(&conflict.base),
        ours_sha256: sha(&conflict.ours),
        theirs_sha256: sha(&conflict.theirs),
    }
}

/// The issues of `issues` split into errors and warnings.
fn split(issues: Vec<Issue>) -> (Vec<Issue>, Vec<Issue>) {
    issues
        .into_iter()
        .partition(|i| i.severity == ferropress_serve::themes::gate::Severity::Error)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn states_parse_and_other_themes_are_refused_with_the_field() {
        assert_eq!(StateRef::parse("live", "from").unwrap(), StateRef::Live);
        assert_eq!(StateRef::parse(" draft ", "from").unwrap(), StateRef::Draft);
        assert_eq!(StateRef::parse("base", "to").unwrap(), StateRef::Base);
        assert_eq!(StateRef::parse("32", "to").unwrap(), StateRef::Revision(32));
        assert_eq!(
            StateRef::parse("r32", "to").unwrap(),
            StateRef::Revision(32)
        );
        for bad in ["0", "", "head", "-1", "other@3"] {
            let (field, _, error) = StateRef::parse(bad, "from").unwrap_err().into_parts();
            assert_eq!(field.as_deref(), Some("from"), "{bad}");
            assert!(matches!(error, AdminError::BadRequest(_)), "{bad}");
        }
    }

    #[test]
    fn a_diff_side_may_name_another_themes_revision() {
        let across = |raw| StateRef::parse_across(raw, "to").unwrap();
        assert_eq!(across("live"), (None, StateRef::Live));
        assert_eq!(across("base"), (None, StateRef::Base));
        assert_eq!(
            across("letterpress-2@12"),
            (Some("letterpress-2".to_owned()), StateRef::Revision(12))
        );
        assert_eq!(
            across(" bold@r3 "),
            (Some("bold".to_owned()), StateRef::Revision(3))
        );
        assert_eq!(
            across("bold@live"),
            (Some("bold".to_owned()), StateRef::Live)
        );
        for bad in [
            "@3",
            "bold@",
            "bold@base",
            "bold@draft",
            "bold@0",
            "a.b@3",
            "bold@3@4",
        ] {
            let (field, _, error) = StateRef::parse_across(bad, "to").unwrap_err().into_parts();
            assert_eq!(field.as_deref(), Some("to"), "{bad}");
            assert!(matches!(error, AdminError::BadRequest(_)), "{bad}");
        }
    }
}
