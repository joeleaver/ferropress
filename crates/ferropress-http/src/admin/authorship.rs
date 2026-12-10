//! Who wrote each entry: one batched `author` link read over a list's ids (the scoping
//! filter for an own-content role) and the authors' names, for the list's Author column,
//! shared by the Post and Page lists, which the admin and the MCP
//! `list_posts`/`list_pages` tools both answer from; and the gate and the write for
//! giving an entry an author other than its creator (an import keeps each post's own
//! author).

use std::collections::HashMap;

use ferropress_core::query::Edge;
use ferropress_core::role::Capability;
use ferropress_core::status::Status;
use ferropress_core::value::{FieldMap, Object, ObjectId, TypeName, Value, now_millis};
use ferropress_core::{PAGE_TYPE, POST_TYPE, USER_TYPE};

use super::posts::parse_status;
use super::{AdminError, AuthedUser};
use crate::AppState;
use crate::fields::str_field;

/// Authorize writing an entry in `author`'s name. One's own needs only what creating
/// needs; anyone else's needs [`Capability::EditOthersContent`] (Editor+, as WordPress's
/// author box), and `author` must be an existing user (a 400 on `author` otherwise). The
/// publish gate is the caller's, made with `author` as the owner, so publishing in
/// someone else's name needs [`Capability::PublishOthersContent`].
pub(super) async fn authorize_author(
    state: &AppState,
    who: &AuthedUser,
    author: ObjectId,
) -> Result<(), AdminError> {
    if author == who.id {
        return Ok(());
    }
    who.require(Capability::EditOthersContent)?;
    match state.store.get(&TypeName::from(USER_TYPE), author).await {
        Ok(_) => Ok(()),
        Err(ferropress_core::error::CoreError::NotFound { .. }) => Err(AdminError::BadRequest(
            format!("no user has the id {}", author.0),
        )
        .on_field("author")),
        Err(e) => Err(e.into()),
    }
}

/// Make `author` the author of the post or page `id` (`type_name` is [`POST_TYPE`] or
/// [`PAGE_TYPE`]). Changing who wrote an entry is editing others' content
/// ([`Capability::EditOthersContent`]), and for an entry in a published state also
/// publishing it ([`Capability::PublishOthersContent`]). Ends with a scalar write, so the
/// change feed carries it and the entry's byline is rebuilt.
pub async fn set_author(
    state: &AppState,
    who: &AuthedUser,
    type_name: &'static str,
    id: u64,
    author: ObjectId,
) -> Result<(), AdminError> {
    debug_assert!(type_name == POST_TYPE || type_name == PAGE_TYPE);
    who.require(Capability::EditOthersContent)?;
    let ty = TypeName::from(type_name);
    let current = state.store.get(&ty, ObjectId(id)).await?;
    let status = str_field(&current, "status")
        .and_then(|s| parse_status(&s))
        .unwrap_or(Status::Draft);
    if status.is_publish_state() {
        who.require(Capability::PublishOthersContent)?;
    }
    authorize_author(state, who, author).await?;
    let edge = Edge {
        type_name: ty.clone(),
        id: ObjectId(id),
        field: "author".to_owned(),
    };
    let links = state.store.get_links(&edge).await?;
    if links.len() == 1 && links[0].0 == author {
        return Ok(());
    }
    for (old, _) in links {
        state.store.unlink(&edge, old).await?;
    }
    state.store.link(&edge, author, FieldMap::new()).await?;
    let mut patch = FieldMap::new();
    patch.insert("updated_at".to_owned(), Value::DateTime(now_millis()));
    state.store.update(&ty, ObjectId(id), patch).await?;
    Ok(())
}

/// The listed entries of one content type, each with the user ids of its `author`
/// link (normally one; none for a CLI-seeded or legacy entry).
pub(super) struct Authored {
    pub(super) rows: Vec<(Object, Vec<ObjectId>)>,
}

impl Authored {
    /// Read the `author` links of `objs` (one store round-trip, the id-only
    /// `get_links_many` fast path) and keep the entries `who` may edit: every one for
    /// Editor+ (`EditOthersContent`), only their own for a lower role. A null-author
    /// (legacy) entry belongs to no one, so the own-only view never shows it.
    pub(super) async fn scoped(
        state: &AppState,
        who: &AuthedUser,
        type_name: &str,
        objs: Vec<Object>,
    ) -> Result<Self, AdminError> {
        let ids: Vec<ObjectId> = objs.iter().map(|o| o.id).collect();
        let authors = state
            .store
            .get_links_many(&TypeName::from(type_name), &ids, "author")
            .await?;
        let rows = objs
            .into_iter()
            .zip(authors)
            .filter(|(_, authors)| who.can_edit_others() || authors.contains(&who.id))
            .collect();
        Ok(Self { rows })
    }
}

/// Every user's name as a list shows it: the display name, else the username.
pub(super) struct AuthorNames(HashMap<ObjectId, String>);

impl AuthorNames {
    /// One `User` scan. The admin's user set is small (accounts are made by an
    /// Administrator), so the whole directory is cheaper than a read per author.
    pub(super) async fn load(state: &AppState) -> Result<Self, AdminError> {
        let users = state.store.scan(&TypeName::from(USER_TYPE)).await?;
        Ok(Self::from_users(&users))
    }

    fn from_users(users: &[Object]) -> Self {
        let text = |user: &Object, field: &str| match user.get(field) {
            Some(Value::String(s)) if !s.trim().is_empty() => Some(s.trim().to_owned()),
            _ => None,
        };
        Self(
            users
                .iter()
                .filter_map(|u| {
                    text(u, "display_name")
                        .or_else(|| text(u, "slug"))
                        .map(|name| (u.id, name))
                })
                .collect(),
        )
    }

    /// The name of an entry's author (its first `author` link), or `None` when it has
    /// none or the user is gone.
    pub(super) fn of(&self, authors: &[ObjectId]) -> Option<String> {
        authors.first().and_then(|id| self.0.get(id)).cloned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn user(id: u64, display_name: &str, username: &str) -> Object {
        Object {
            type_name: TypeName::from(USER_TYPE),
            id: ObjectId(id),
            fields: HashMap::from([
                (
                    "display_name".to_owned(),
                    Value::String(display_name.to_owned()),
                ),
                ("slug".to_owned(), Value::String(username.to_owned())),
            ]),
        }
    }

    #[test]
    fn names_prefer_the_display_name_then_the_username() {
        let names = AuthorNames::from_users(&[user(1, "Joe Leaver", "joe"), user(2, "  ", "ann")]);
        assert_eq!(names.of(&[ObjectId(1)]).as_deref(), Some("Joe Leaver"));
        assert_eq!(names.of(&[ObjectId(2)]).as_deref(), Some("ann"));
    }

    #[test]
    fn an_entry_without_a_known_author_has_no_name() {
        let names = AuthorNames::from_users(&[user(1, "Joe", "joe")]);
        assert_eq!(names.of(&[]), None);
        assert_eq!(names.of(&[ObjectId(9)]), None);
    }
}
