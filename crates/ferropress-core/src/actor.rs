//! Who made a change, and with which credential: what history and the audit trail
//! record about the caller (`docs/design/theme-editing.md`, sections 5.3 and 5.4).
//!
//! A request authenticates with an admin **session** cookie or an **API token**
//! (`docs/mcp.md`). Which one is never used to allow or refuse anything: a token
//! acts with its user's current role, exactly as the session does. It is only
//! recorded, so history can say "revision 14: Ann, with the agent token
//! `fpat_k3J9…`", and so a revoked token's changes can be found.

use crate::value::ObjectId;

/// How the caller authenticated.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Credential {
    /// The admin's signed session cookie.
    Session,
    /// An API token, named by its row id and hint. Never its secret.
    Token(TokenRef),
    /// A command run on the server's own machine (`ferropress-server import …`), as
    /// the user it names: whoever can run it already holds the store.
    Cli,
}

impl Credential {
    /// The channel a change came through, as a theme revision's `source`
    /// records it: `admin` for a session, `mcp` for a token, `cli` for a command. API tokens are
    /// accepted only by the MCP endpoint and the admin's own routes take only
    /// the session cookie, so the credential decides the channel.
    pub fn channel(&self) -> &'static str {
        match self {
            Credential::Session => "admin",
            Credential::Token(_) => "mcp",
            Credential::Cli => "cli",
        }
    }

    /// The token, if the caller used one.
    pub fn token(&self) -> Option<&TokenRef> {
        match self {
            Credential::Session | Credential::Cli => None,
            Credential::Token(token) => Some(token),
        }
    }

    /// The stored `via_token` field: the token's [`TokenRef::to_field`], or
    /// `""` for a session.
    pub fn via_token(&self) -> String {
        self.token().map(TokenRef::to_field).unwrap_or_default()
    }
}

/// An API token as a record names it: its `ApiToken` row id and its hint (the
/// first characters of the secret, as the token list shows them). The row may
/// since have been revoked; the hint still says which token it was.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TokenRef {
    pub id: ObjectId,
    pub hint: String,
}

impl TokenRef {
    /// The stored form, `<id>:<hint>` (`42:fpat_k3J9xQ…`).
    pub fn to_field(&self) -> String {
        format!("{}:{}", self.id.0, self.hint)
    }

    /// Read a stored `via_token` back: `None` for `""` (a session, or the
    /// system) and for anything not in the [`to_field`](Self::to_field) form.
    pub fn from_field(field: &str) -> Option<Self> {
        let (id, hint) = field.split_once(':')?;
        if id.is_empty() || !id.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        Some(TokenRef {
            id: ObjectId(id.parse().ok()?),
            hint: hint.to_owned(),
        })
    }
}

/// The person (and credential) behind a change: what a revision's and an audit
/// row's `author`, `author_name` and `via_token` fields record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Actor {
    /// The `User` row.
    pub user: ObjectId,
    /// The name history shows, kept as text so it survives the user's deletion.
    pub name: String,
    pub credential: Credential,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_token_round_trips_through_its_stored_form() {
        let token = TokenRef {
            id: ObjectId(42),
            hint: "fpat_k3J9xQ…".to_owned(),
        };
        assert_eq!(token.to_field(), "42:fpat_k3J9xQ…");
        assert_eq!(TokenRef::from_field(&token.to_field()), Some(token.clone()));
        assert_eq!(Credential::Token(token).via_token(), "42:fpat_k3J9xQ…");
    }

    #[test]
    fn a_session_stores_no_token_and_comes_through_the_admin() {
        assert_eq!(Credential::Session.via_token(), "");
        assert_eq!(Credential::Session.channel(), "admin");
        assert_eq!(TokenRef::from_field(""), None);
        assert_eq!(TokenRef::from_field("x:fpat_a"), None);
        assert_eq!(TokenRef::from_field(":fpat_a"), None);
        let token = Credential::Token(TokenRef {
            id: ObjectId(1),
            hint: "h".to_owned(),
        });
        assert_eq!(token.channel(), "mcp");
    }
}
