//! Who may import: proof that the caller holds [`Capability::ImportContent`]
//! (`docs/import.md`, *Who may import*).
//!
//! Only Administrators hold it, as in WordPress. An import makes accounts, categories,
//! menus and redirects and writes posts in every author's name, so the role that may do
//! all of that is the one that may import. An [`Importer`] can be had only by passing
//! that check, so the import ([`super::apply`]) and its jobs ([`super::jobs`]), which
//! take one, cannot be reached without it from the admin's routes, MCP or the command
//! line alike. The check reads the role the caller has now (an `AuthedUser` is built
//! from the stored user on every request), and an API token acts with its user's role.

use ferropress_core::role::Capability;

use crate::admin::{AdminError, AuthedUser};

/// What a refused caller is told, on every entry point.
pub const ONLY_ADMINISTRATORS: &str = "only Administrators can import a WordPress export";

/// A user allowed to import. Made only by [`authorize`](Self::authorize).
#[derive(Debug, Clone)]
pub struct Importer {
    who: AuthedUser,
}

impl Importer {
    /// `who` as an importer, if their role holds [`Capability::ImportContent`]; else
    /// 403, saying who may.
    pub fn authorize(who: &AuthedUser) -> Result<Self, AdminError> {
        if who.role.has(Capability::ImportContent) {
            Ok(Importer { who: who.clone() })
        } else {
            Err(AdminError::ForbiddenBecause(ONLY_ADMINISTRATORS.to_owned()))
        }
    }

    /// The importing user: every write goes through the services as them.
    pub fn user(&self) -> &AuthedUser {
        &self.who
    }
}
