//! The one way this binary turns typed-in account details into a `User` row's
//! inputs, shared by the `create-user` command and the bootstrap admin
//! provisioned at `serve` startup: the same rules ([`ferropress_core::users`]),
//! the same defaults, the same Argon2 hash.

use anyhow::Result;

use ferropress_auth::hash_password;
use ferropress_core::role::Role;
use ferropress_core::users::{self, NewUser};

/// An account whose every input passed the account rules, password not yet
/// hashed (hashing is slow, so it waits until the row is really written).
pub struct ValidatedAccount {
    username: String,
    display_name: String,
    email: String,
    role: Role,
    password: String,
}

/// Never prints the password.
impl std::fmt::Debug for ValidatedAccount {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ValidatedAccount")
            .field("username", &self.username)
            .field("display_name", &self.display_name)
            .field("email", &self.email)
            .field("role", &self.role)
            .finish_non_exhaustive()
    }
}

impl ValidatedAccount {
    /// Check an account's inputs. The display name defaults to the username,
    /// and the email to `<username>@localhost`.
    pub fn new(
        username: &str,
        password: &str,
        role: &str,
        display_name: Option<&str>,
        email: Option<&str>,
    ) -> Result<Self> {
        let role = users::parse_role(role)?;
        let username = users::validate_username(username)?;
        users::validate_password(password)?;
        let display_name = users::validate_display_name(display_name.unwrap_or(&username))?;
        let email = match email {
            Some(email) => users::validate_email(email)?,
            None => format!("{username}@localhost"),
        };
        Ok(Self {
            username,
            display_name,
            email,
            role,
            password: password.to_owned(),
        })
    }

    /// The (trimmed) login name.
    pub fn username(&self) -> &str {
        &self.username
    }

    /// The (trimmed, or defaulted) email.
    pub fn email(&self) -> &str {
        &self.email
    }

    /// The role.
    pub fn role(&self) -> Role {
        self.role
    }

    /// Hash the password (Argon2id, `ferropress_auth::hash_password`) and
    /// return the account as [`users::new_user_fields`] takes it.
    pub fn into_new_user(self) -> Result<NewUser> {
        let password_hash =
            hash_password(&self.password).map_err(|e| anyhow::anyhow!("hashing password: {e}"))?;
        Ok(NewUser {
            username: self.username,
            display_name: self.display_name,
            email: self.email,
            role: self.role,
            password_hash,
        })
    }
}
