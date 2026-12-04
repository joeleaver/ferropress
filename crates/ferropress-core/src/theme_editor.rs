//! Who may edit themes: proof that the caller holds [`Capability::ManageThemes`]
//! (`docs/design/theme-editing.md`, sections 5.1 to 5.3).
//!
//! Theme code is site-wide script, so all of theme editing (reading drafts, diffs and
//! history as well as writing, publishing, reverting and forking) needs
//! `ManageThemes`, which only Administrators hold. A [`ThemeEditor`] can be had only
//! by passing that check, so a theme-editing service that takes one cannot be reached
//! without it, from the admin's routes or from MCP alike. The check is only as good as
//! the role it is given: callers pass the role as stored now, which in the HTTP layer
//! means going through `AuthedUser::theme_editor`, never building one from a role of
//! their own choosing.
//!
//! An API token acts with its user's current role and has no scope of its own (owner's
//! decisions Q2 and Q3): an Administrator's token is a `ThemeEditor` exactly as their
//! session is, and an Editor's is not. The credential is only recorded
//! ([`Actor::credential`]), never consulted here.

use crate::actor::Actor;
use crate::role::{Capability, Role};

/// The caller lacks [`Capability::ManageThemes`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NotAThemeEditor;

impl std::fmt::Display for NotAThemeEditor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("editing themes needs the manage_themes capability (Administrators)")
    }
}

impl std::error::Error for NotAThemeEditor {}

/// An actor allowed to edit themes. Made only by [`authorize`](Self::authorize).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThemeEditor {
    actor: Actor,
}

impl ThemeEditor {
    /// `actor`, whose role as stored now is `role`, as a theme editor, if that role
    /// grants [`Capability::ManageThemes`].
    pub fn authorize(actor: Actor, role: Role) -> Result<Self, NotAThemeEditor> {
        if role.has(Capability::ManageThemes) {
            Ok(Self { actor })
        } else {
            Err(NotAThemeEditor)
        }
    }

    /// Who is editing, and with which credential: what history records.
    pub fn actor(&self) -> &Actor {
        &self.actor
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actor::{Credential, TokenRef};
    use crate::value::ObjectId;

    fn actor(credential: Credential) -> Actor {
        Actor {
            user: ObjectId(1),
            name: "Ann".to_owned(),
            credential,
        }
    }

    #[test]
    fn only_an_administrator_session_or_token_edits_themes() {
        let token = Credential::Token(TokenRef {
            id: ObjectId(9),
            hint: "fpat_a…".to_owned(),
        });
        for credential in [Credential::Session, token] {
            for role in [
                Role::Subscriber,
                Role::Contributor,
                Role::Author,
                Role::Editor,
            ] {
                assert_eq!(
                    ThemeEditor::authorize(actor(credential.clone()), role),
                    Err(NotAThemeEditor),
                    "{role:?} with {credential:?}"
                );
            }
            let editor = ThemeEditor::authorize(actor(credential.clone()), Role::Administrator)
                .expect("an Administrator edits themes");
            assert_eq!(editor.actor().credential, credential);
        }
    }
}
