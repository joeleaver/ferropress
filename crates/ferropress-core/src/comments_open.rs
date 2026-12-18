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

use crate::value::{Object, Value};

/// The `Post`/`Page` field that holds the setting (`Bool`, optional).
pub const COMMENTS_OPEN_FIELD: &str = "comments_open";

/// Whether `obj` (a `Post` or `Page`) takes new comments: `true` unless its
/// [`COMMENTS_OPEN_FIELD`] is stored as `false`. A missing field, or one holding anything but
/// a bool, reads as open.
pub fn comments_open(obj: &Object) -> bool {
    !matches!(obj.get(COMMENTS_OPEN_FIELD), Some(Value::Bool(false)))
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
}
