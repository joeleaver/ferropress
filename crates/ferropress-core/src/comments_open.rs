//! Whether a post or page takes new comments: its stored `comments_open` field.
//!
//! An author closes comments on one entry (the admin editors, MCP, or a WordPress import of a
//! post whose `<wp:comment_status>` is `closed`). A closed entry keeps showing its approved
//! comments and moderation works on it as before; only the public comment endpoint refuses new
//! comments and replies.
//!
//! The field is optional at rest: an entry written before it existed has no value, and reads
//! as **open**, as every entry was then. Only an explicit `false` closes comments, so every
//! reader goes through [`comments_open`] rather than reading the field itself.
//!
//! ## The site-wide setting
//!
//! The owner can also close comments on the whole site: the [`SITE_COMMENTS_OPEN_KEY`]
//! setting (Settings › Discussion, or MCP's `update_settings`). Closed site-wide means closed
//! on every entry, old ones included, whatever each entry's own setting says; open site-wide
//! (the default) leaves each entry's own setting in force. So an entry takes new comments
//! only when both are open ([`takes_comments`]). Turning it back on restores every entry's
//! own setting, since closing the site changes none of them.

use crate::SETTING_TYPE;
use crate::error::Result;
use crate::query::{Compare, FilterSpec};
use crate::store::RhypeStore;
use crate::value::{Object, TypeName, Value};

/// The site setting that closes comments everywhere: a JSON boolean, `true` (the default)
/// for open.
pub const SITE_COMMENTS_OPEN_KEY: &str = "discussion.comments_open";

/// The `Post`/`Page` field that holds the setting (`Bool`, optional).
pub const COMMENTS_OPEN_FIELD: &str = "comments_open";

/// Whether `obj` (a `Post` or `Page`) takes new comments: `true` unless its
/// [`COMMENTS_OPEN_FIELD`] is stored as `false`. A missing field, or one holding anything but
/// a bool, reads as open.
pub fn comments_open(obj: &Object) -> bool {
    !matches!(obj.get(COMMENTS_OPEN_FIELD), Some(Value::Bool(false)))
}

/// Whether an entry takes new comments: the site's setting and the entry's own both open.
pub fn takes_comments(site_open: bool, entry: &Object) -> bool {
    site_open && comments_open(entry)
}

/// Whether the site takes new comments, read from the store: `true` unless the
/// [`SITE_COMMENTS_OPEN_KEY`] row holds the JSON `false`. One indexed lookup, so the comment
/// endpoint can read it on every request instead of trusting a cached copy.
pub async fn site_comments_open(store: &dyn RhypeStore) -> Result<bool> {
    let rows = store
        .filter(FilterSpec {
            type_name: TypeName::from(SETTING_TYPE),
            field: "key".to_owned(),
            op: Compare::Eq,
            value: Value::String(SITE_COMMENTS_OPEN_KEY.to_owned()),
            limit: Some(1),
        })
        .await?;
    Ok(rows.first().is_none_or(|row| match row.get("value") {
        Some(Value::String(raw)) => stored_open(raw),
        _ => true,
    }))
}

/// Whether a stored setting value (JSON text) leaves comments open: anything but `false`, as
/// the settings form reads a value it can't use as its default.
fn stored_open(raw: &str) -> bool {
    !matches!(
        serde_json::from_str::<serde_json::Value>(raw),
        Ok(serde_json::Value::Bool(false))
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::value::{FieldMap, ObjectId, TypeName};

    fn entry(value: Option<Value>) -> Object {
        let mut fields = FieldMap::new();
        if let Some(value) = value {
            fields.insert(COMMENTS_OPEN_FIELD.to_owned(), value);
        }
        Object {
            type_name: TypeName::from("Post"),
            id: ObjectId(1),
            fields,
        }
    }

    #[test]
    fn only_a_stored_false_closes_comments() {
        assert!(
            comments_open(&entry(None)),
            "an entry from before the field is open"
        );
        assert!(comments_open(&entry(Some(Value::Bool(true)))));
        assert!(!comments_open(&entry(Some(Value::Bool(false)))));
        assert!(
            comments_open(&entry(Some(Value::String("closed".to_owned())))),
            "a value of another kind is not a setting"
        );
    }

    #[test]
    fn the_site_setting_closes_every_entry_and_open_defers_to_each() {
        let open = entry(None);
        let closed = entry(Some(Value::Bool(false)));
        assert!(takes_comments(true, &open));
        assert!(
            !takes_comments(true, &closed),
            "the entry's own setting stands"
        );
        assert!(
            !takes_comments(false, &open),
            "closed site-wide closes every entry"
        );
        assert!(!takes_comments(false, &closed));
    }

    #[test]
    fn only_a_stored_json_false_closes_the_site() {
        assert!(!stored_open("false"));
        assert!(!stored_open(" false "));
        assert!(stored_open("true"));
        assert!(stored_open("\"false\""), "a string is not the setting");
        assert!(stored_open("not json"));
    }
}
