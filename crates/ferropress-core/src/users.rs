//! User accounts: the input rules for a new or edited account and the one
//! field set a new `User` row is written with.
//!
//! Both the `create-user` CLI and the admin Users API create accounts. They share
//! this module so an account made either way is the same row, checked by the same
//! rules. Password *hashing* is not here (core does not depend on
//! `ferropress-auth`); callers pass the Argon2 hash in. Password *changes* go
//! through [`crate::session::set_password_hash`], which also revokes sessions.

use std::collections::HashMap;

use crate::USER_TYPE;
use crate::error::Result;
use crate::query::{Compare, FilterSpec};
use crate::role::Role;
use crate::store::RhypeStore;
use crate::value::{FieldMap, Object, TypeName, Value, now_millis};

/// The shortest password an account may be given.
pub const MIN_PASSWORD_CHARS: usize = 8;
/// The longest password accepted. Argon2 hashes any length, but an unbounded
/// input is a cheap way to make the server do expensive work.
pub const MAX_PASSWORD_CHARS: usize = 1024;
/// The longest login name.
pub const MAX_USERNAME_CHARS: usize = 60;
/// The longest display name.
pub const MAX_DISPLAY_NAME_CHARS: usize = 100;
/// The longest email address (RFC 5321's path limit).
pub const MAX_EMAIL_CHARS: usize = 254;

/// An account input that breaks a rule, naming the input it concerns.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InvalidInput {
    /// The request field at fault (`username`, `email`, `display_name`,
    /// `password`, `role`).
    pub field: &'static str,
    /// A message fit to show the person who typed the value.
    pub message: String,
}

impl InvalidInput {
    fn new(field: &'static str, message: impl Into<String>) -> Self {
        Self {
            field,
            message: message.into(),
        }
    }
}

impl std::fmt::Display for InvalidInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.field, self.message)
    }
}

impl std::error::Error for InvalidInput {}

/// Check a login name and return it trimmed. Letters, digits and `. _ - @` only
/// (WordPress's set, less the space), at most [`MAX_USERNAME_CHARS`].
pub fn validate_username(raw: &str) -> std::result::Result<String, InvalidInput> {
    let name = raw.trim();
    if name.is_empty() {
        return Err(InvalidInput::new("username", "enter a username"));
    }
    if name.chars().count() > MAX_USERNAME_CHARS {
        return Err(InvalidInput::new(
            "username",
            format!("a username has at most {MAX_USERNAME_CHARS} characters"),
        ));
    }
    if !name
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '@'))
    {
        return Err(InvalidInput::new(
            "username",
            "use only letters, digits, and . _ - @",
        ));
    }
    Ok(name.to_owned())
}

/// Check a display name and return it trimmed: not blank, at most
/// [`MAX_DISPLAY_NAME_CHARS`], no control characters.
pub fn validate_display_name(raw: &str) -> std::result::Result<String, InvalidInput> {
    let name = raw.trim();
    if name.is_empty() {
        return Err(InvalidInput::new("display_name", "enter a display name"));
    }
    if name.chars().count() > MAX_DISPLAY_NAME_CHARS {
        return Err(InvalidInput::new(
            "display_name",
            format!("a display name has at most {MAX_DISPLAY_NAME_CHARS} characters"),
        ));
    }
    if name.chars().any(char::is_control) {
        return Err(InvalidInput::new(
            "display_name",
            "a display name can't contain control characters",
        ));
    }
    Ok(name.to_owned())
}

/// Check an email address and return it trimmed: one `@` with text on both
/// sides, no whitespace, at most [`MAX_EMAIL_CHARS`]. Deliverability is not
/// checked (there is no mail sending yet).
pub fn validate_email(raw: &str) -> std::result::Result<String, InvalidInput> {
    let email = raw.trim();
    let shaped = match email.split_once('@') {
        Some((local, domain)) => !local.is_empty() && !domain.is_empty() && !domain.contains('@'),
        None => false,
    };
    if !shaped || email.chars().any(char::is_whitespace) {
        return Err(InvalidInput::new("email", "enter an email address"));
    }
    if email.chars().count() > MAX_EMAIL_CHARS {
        return Err(InvalidInput::new(
            "email",
            format!("an email address has at most {MAX_EMAIL_CHARS} characters"),
        ));
    }
    Ok(email.to_owned())
}

/// Check a new password's length (it is never trimmed: spaces count).
pub fn validate_password(password: &str) -> std::result::Result<(), InvalidInput> {
    let chars = password.chars().count();
    if chars < MIN_PASSWORD_CHARS {
        return Err(InvalidInput::new(
            "password",
            format!("a password has at least {MIN_PASSWORD_CHARS} characters"),
        ));
    }
    if chars > MAX_PASSWORD_CHARS {
        return Err(InvalidInput::new(
            "password",
            format!("a password has at most {MAX_PASSWORD_CHARS} characters"),
        ));
    }
    Ok(())
}

/// Parse a role name (`subscriber` … `administrator`, any case).
pub fn parse_role(raw: &str) -> std::result::Result<Role, InvalidInput> {
    raw.trim().to_ascii_lowercase().parse().map_err(|_| {
        InvalidInput::new(
            "role",
            format!(
                "unknown role {raw:?} (expected subscriber, contributor, author, editor or administrator)"
            ),
        )
    })
}

/// A new account, already validated (see the `validate_*` functions).
pub struct NewUser {
    pub username: String,
    pub display_name: String,
    pub email: String,
    pub role: Role,
    /// The Argon2 PHC string (`ferropress_auth::hash_password`).
    pub password_hash: String,
}

/// The `User` row fields for `user`, with a fresh `uuid` and `created_at`.
pub fn new_user_fields(user: NewUser) -> FieldMap {
    let mut fields: FieldMap = HashMap::new();
    fields.insert(
        "plaintext".to_owned(),
        Value::String(user_plaintext(&user.display_name, "")),
    );
    fields.insert("slug".to_owned(), Value::String(user.username));
    fields.insert(
        "uuid".to_owned(),
        Value::String(uuid::Uuid::now_v7().to_string()),
    );
    fields.insert("email".to_owned(), Value::String(user.email));
    fields.insert("display_name".to_owned(), Value::String(user.display_name));
    fields.insert(
        "role".to_owned(),
        Value::String(user.role.as_str().to_owned()),
    );
    fields.insert(
        "password_hash".to_owned(),
        Value::String(user.password_hash),
    );
    fields.insert("created_at".to_owned(), Value::DateTime(now_millis()));
    fields
}

/// The `User.plaintext` search source: the display name, then the bio.
pub fn user_plaintext(display_name: &str, bio: &str) -> String {
    if bio.is_empty() {
        display_name.to_owned()
    } else {
        format!("{display_name}\n{bio}")
    }
}

/// The user whose `field` (a unique one: `slug` or `email`) equals `value`.
pub async fn find_user_by(
    store: &dyn RhypeStore,
    field: &str,
    value: &str,
) -> Result<Option<Object>> {
    Ok(store
        .filter(FilterSpec {
            type_name: TypeName::from(USER_TYPE),
            field: field.to_owned(),
            op: Compare::Eq,
            value: Value::String(value.to_owned()),
            limit: Some(1),
        })
        .await?
        .into_iter()
        .next())
}

/// How many users hold `role`.
pub async fn count_with_role(store: &dyn RhypeStore, role: Role) -> Result<usize> {
    Ok(store
        .filter(FilterSpec {
            type_name: TypeName::from(USER_TYPE),
            field: "role".to_owned(),
            op: Compare::Eq,
            value: Value::String(role.as_str().to_owned()),
            limit: None,
        })
        .await?
        .len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn username_rules() {
        assert_eq!(validate_username("  jane.doe ").unwrap(), "jane.doe");
        assert_eq!(validate_username("a@b_c-d").unwrap(), "a@b_c-d");
        for bad in ["", "   ", "jane doe", "jané", "a/b", &"x".repeat(61)] {
            assert_eq!(
                validate_username(bad).unwrap_err().field,
                "username",
                "{bad:?}"
            );
        }
    }

    #[test]
    fn email_rules() {
        assert_eq!(validate_email(" a@b.test ").unwrap(), "a@b.test");
        for bad in ["", "ab", "@b", "a@", "a@b@c", "a b@c"] {
            assert_eq!(validate_email(bad).unwrap_err().field, "email", "{bad:?}");
        }
    }

    #[test]
    fn password_length_counts_characters_untrimmed() {
        assert!(validate_password("1234567").is_err());
        assert!(validate_password("12345678").is_ok());
        assert!(validate_password("        ").is_ok());
        assert!(validate_password(&"é".repeat(MAX_PASSWORD_CHARS)).is_ok());
        assert!(validate_password(&"é".repeat(MAX_PASSWORD_CHARS + 1)).is_err());
    }

    #[test]
    fn display_name_rules() {
        assert_eq!(validate_display_name(" Jane ").unwrap(), "Jane");
        assert!(validate_display_name(" ").is_err());
        assert!(validate_display_name("a\u{7}b").is_err());
    }

    #[test]
    fn role_names_round_trip() {
        for role in [
            Role::Subscriber,
            Role::Contributor,
            Role::Author,
            Role::Editor,
            Role::Administrator,
        ] {
            assert_eq!(parse_role(role.as_str()).unwrap(), role);
        }
        assert_eq!(parse_role(" Editor ").unwrap(), Role::Editor);
        assert_eq!(parse_role("root").unwrap_err().field, "role");
    }
}
