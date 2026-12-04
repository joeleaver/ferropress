//! The API-tokens section's pure rules: the name check (the server's own), where a
//! new row goes, and the words shown. No DOM, so they test off the browser.

use ferropress_core::api_tokens::validate_name;
use ferropress_core::error::CoreError;

use crate::api::{ApiTokenRow, Rejection, TOKEN_NAME_FIELD};

/// The name to send, or the refusal to show under the name field. The same rule the
/// server runs (`ferropress_core::api_tokens::validate_name`), so a blank or overlong
/// name is caught before anything is sent; the server stays the authority.
pub(super) fn check_name(raw: &str) -> Result<String, Rejection> {
    validate_name(raw).map_err(|e| Rejection {
        message: match e {
            CoreError::Validation(message) => sentence(&message),
            other => other.to_string(),
        },
        field: Some(TOKEN_NAME_FIELD.to_owned()),
    })
}

/// The core's lower-case message as a sentence ("a token needs a name" → "A token
/// needs a name.").
fn sentence(message: &str) -> String {
    let mut chars = message.chars();
    let Some(first) = chars.next() else {
        return String::new();
    };
    let mut out: String = first.to_uppercase().chain(chars).collect();
    if !out.ends_with('.') {
        out.push('.');
    }
    out
}

/// The Copy button's id, so focus can move to it when the one-time panel opens.
pub(super) const COPY_BUTTON_ID: &str = "api-token-copy";

/// Why Create does nothing while a new token's panel is up.
pub(super) const CLOSE_FIRST: &str =
    "Close the new token\u{2019}s panel first. Its token can\u{2019}t be shown again.";

/// Put a just-made token at the top (the list is newest first), replacing a row with
/// its id should a reload have fetched it already.
pub(super) fn add_newest(rows: &mut Vec<ApiTokenRow>, row: ApiTokenRow) {
    rows.retain(|r| r.id != row.id);
    rows.insert(0, row);
}

/// A row's list key: its id and everything it shows, so a changed row is redrawn.
pub(super) fn row_key(row: &ApiTokenRow) -> String {
    format!(
        "{}:{:?}:{:?}:{}",
        row.id, row.created_at, row.last_used_at, row.name
    )
}

/// Token `id`'s name, for messages ("" if it isn't listed).
pub(super) fn name_of(rows: &[ApiTokenRow], id: u64) -> String {
    rows.iter()
        .find(|r| r.id == id)
        .map(|r| r.name.clone())
        .unwrap_or_default()
}

/// The confirmation after a revoke.
pub(super) fn revoked_message(name: &str) -> String {
    if name.is_empty() {
        "Token revoked. Anything using it has stopped working.".to_owned()
    } else {
        format!("Revoked \u{201C}{name}\u{201D}. Anything using it has stopped working.")
    }
}

/// The question a row asks before revoking.
pub(super) fn revoke_question(name: &str) -> String {
    format!(
        "Revoke \u{201C}{name}\u{201D}? Anything using it stops working at once. \
         This can\u{2019}t be undone."
    )
}

/// The one-time panel's heading.
pub(super) fn fresh_title(name: &str) -> String {
    format!("Copy your new token \u{201C}{name}\u{201D} now")
}

/// The "N tokens" count line.
pub(super) fn count_label(n: usize) -> String {
    match n {
        1 => "1 token".to_owned(),
        n => format!("{n} tokens"),
    }
}

/// A "Last used" cell from the relative time (`""` when never used).
pub(super) fn last_used_label(relative: String) -> String {
    if relative.is_empty() {
        "Never".to_owned()
    } else {
        relative
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(id: u64, name: &str) -> ApiTokenRow {
        ApiTokenRow {
            id,
            name: name.to_owned(),
            ..ApiTokenRow::default()
        }
    }

    #[test]
    fn names_are_checked_by_the_servers_rule_and_refused_on_the_name_field() {
        assert_eq!(check_name("  laptop agent ").unwrap(), "laptop agent");
        let blank = check_name("   ").unwrap_err();
        assert_eq!(blank.field.as_deref(), Some(TOKEN_NAME_FIELD));
        assert_eq!(blank.message, "A token needs a name.");
        let long = check_name(&"x".repeat(101)).unwrap_err();
        assert_eq!(long.message, "A token name is at most 100 characters.");
        assert!(check_name("tab\there").is_err());
    }

    #[test]
    fn a_new_token_goes_on_top_once() {
        let mut rows = vec![row(3, "old"), row(5, "fresh")];
        add_newest(&mut rows, row(5, "fresh"));
        assert_eq!(
            rows.iter().map(|r| r.id).collect::<Vec<_>>(),
            vec![5, 3],
            "a reload that already fetched it must not list it twice"
        );
        add_newest(&mut rows, row(9, "newer"));
        assert_eq!(rows[0].id, 9);
    }

    #[test]
    fn a_rows_key_changes_with_what_it_shows() {
        let before = row(3, "ci");
        let used = ApiTokenRow {
            last_used_at: Some(60_000),
            ..before.clone()
        };
        assert_eq!(row_key(&before), row_key(&before.clone()));
        assert_ne!(row_key(&before), row_key(&used));
        assert_ne!(row_key(&before), row_key(&row(4, "ci")));
    }

    #[test]
    fn words() {
        let rows = vec![row(3, "ci bot")];
        assert_eq!(name_of(&rows, 3), "ci bot");
        assert_eq!(name_of(&rows, 4), "");
        assert!(revoked_message("ci bot").starts_with("Revoked \u{201C}ci bot\u{201D}."));
        assert!(revoked_message("").starts_with("Token revoked."));
        assert!(revoke_question("ci bot").contains("can\u{2019}t be undone"));
        assert_eq!(count_label(1), "1 token");
        assert_eq!(count_label(0), "0 tokens");
        assert_eq!(last_used_label(String::new()), "Never");
        assert_eq!(last_used_label("3h ago".to_owned()), "3h ago");
    }
}
