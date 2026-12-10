//! Writing a comment from the admin side: a moderator adding one in any status, with its
//! author, address and date as given, and editing one's text and author. An import uses
//! these to carry another site's comments over. The fields obey the same rules as a
//! visitor's comment ([`crate::comment_fields`]); the gate is
//! [`Capability::CommentModerate`], since choosing a comment's status is moderating it.

use ferropress_core::role::Capability;
use ferropress_core::value::{FieldMap, Object, ObjectId, TypeName, Value};
use ferropress_core::{COMMENT_TYPE, CommentStatus, Edge, PAGE_TYPE, POST_TYPE, USER_TYPE};

use super::CommentRow;
use super::rows::one_row;
use crate::AppState;
use crate::admin::{AdminError, AuthedUser, reconcile_to_one};
use crate::comment_fields;

/// What a comment is on: a post or a page, by id.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommentOn {
    Post(u64),
    Page(u64),
}

impl CommentOn {
    fn type_name(self) -> &'static str {
        match self {
            CommentOn::Post(_) => POST_TYPE,
            CommentOn::Page(_) => PAGE_TYPE,
        }
    }

    fn id(self) -> ObjectId {
        match self {
            CommentOn::Post(id) | CommentOn::Page(id) => ObjectId(id),
        }
    }

    /// The comment's relation field that points at it.
    fn field(self) -> &'static str {
        match self {
            CommentOn::Post(_) => "post",
            CommentOn::Page(_) => "page",
        }
    }
}

/// Who wrote a comment and what it says: the parts [`create`] and [`edit`] both write.
#[derive(Debug, Clone, Default)]
pub struct CommentText {
    pub author_name: String,
    pub author_email: Option<String>,
    pub author_url: Option<String>,
    pub author_ip: Option<String>,
    /// The site account that wrote it, if any.
    pub user: Option<ObjectId>,
    /// Plain text; paragraphs separated by blank lines.
    pub body: String,
}

/// A comment to add.
#[derive(Debug, Clone)]
pub struct NewComment {
    pub on: CommentOn,
    /// The comment it replies to, which must be on the same post or page.
    pub parent: Option<u64>,
    pub text: CommentText,
    pub status: CommentStatus,
    /// When it was written (epoch millis); now when absent.
    pub created_at: Option<i64>,
}

/// Add a comment to a post or page, in any status. Unlike a visitor's comment, the post
/// or page need not be published (an import carries comments on drafts too).
pub async fn create(
    state: &AppState,
    who: &AuthedUser,
    new: NewComment,
) -> Result<CommentRow, AdminError> {
    who.require(Capability::CommentModerate)?;
    let mut fields = text_fields(state, &new.text).await?;
    let on = new.on;
    state
        .store
        .get(&TypeName::from(on.type_name()), on.id())
        .await
        .map_err(|e| not_found_as(e, on.field(), "no such post or page"))?;

    let _guard = state.comment_lock.lock().await;
    if let Some(parent) = new.parent {
        let thread = state
            .store
            .get_links(&Edge {
                type_name: TypeName::from(on.type_name()),
                id: on.id(),
                field: "comments".to_owned(),
            })
            .await?;
        if !thread.iter().any(|(id, _)| id.0 == parent) {
            return Err(AdminError::BadRequest(
                "the parent is not a comment on the same post or page".to_owned(),
            )
            .on_field("parent"));
        }
        fields.insert("parent".to_owned(), Value::U64(parent));
    }
    fields.insert(
        "status".to_owned(),
        Value::String(new.status.as_str().to_owned()),
    );
    let created_at = new.created_at.unwrap_or_else(|| state.clock.now_millis());
    fields.insert("created_at".to_owned(), Value::DateTime(created_at));
    fields.insert(on.field().to_owned(), Value::U64(on.id().0));
    if let Some(user) = new.text.user {
        fields.insert("author".to_owned(), Value::U64(user.0));
    }
    let id = state
        .store
        .create(&TypeName::from(COMMENT_TYPE), fields)
        .await?;
    let obj = state.store.get(&TypeName::from(COMMENT_TYPE), id).await?;
    one_row(state, &obj).await
}

/// Rewrite a comment's author and text, keeping its status, date, thread and place.
/// Status changes go through [`super::service::moderate`].
pub async fn edit(
    state: &AppState,
    who: &AuthedUser,
    id: u64,
    text: CommentText,
) -> Result<CommentRow, AdminError> {
    who.require(Capability::CommentModerate)?;
    let mut fields = text_fields(state, &text).await?;
    let comment_type = TypeName::from(COMMENT_TYPE);
    let _guard = state.comment_lock.lock().await;
    state.store.get(&comment_type, ObjectId(id)).await?;
    // A cleared optional field is written empty, so an edit can remove it.
    for field in ["author_email", "author_url", "author_ip"] {
        fields
            .entry(field.to_owned())
            .or_insert_with(|| Value::String(String::new()));
    }
    let author = Edge {
        type_name: comment_type.clone(),
        id: ObjectId(id),
        field: "author".to_owned(),
    };
    reconcile_to_one(&state.store, &author, text.user).await?;
    // The scalar write last, so the change feed carries the edit after the link moved.
    state
        .store
        .update(&comment_type, ObjectId(id), fields)
        .await?;
    let obj: Object = state.store.get(&comment_type, ObjectId(id)).await?;
    one_row(state, &obj).await
}

/// Validate `text` and turn it into the comment's scalar fields (no relations).
async fn text_fields(state: &AppState, text: &CommentText) -> Result<FieldMap, AdminError> {
    let bad = |field: &'static str| {
        move |msg: String| -> AdminError { AdminError::BadRequest(msg).on_field(field) }
    };
    let name = comment_fields::author_name(&text.author_name).map_err(bad("author_name"))?;
    let body = comment_fields::body(&text.body).map_err(bad("body"))?;
    let email =
        comment_fields::author_email(text.author_email.as_deref()).map_err(bad("author_email"))?;
    let url = comment_fields::author_url(text.author_url.as_deref()).map_err(bad("author_url"))?;
    let ip = comment_fields::author_ip(text.author_ip.as_deref()).map_err(bad("author_ip"))?;
    if let Some(user) = text.user {
        state
            .store
            .get(&TypeName::from(USER_TYPE), user)
            .await
            .map_err(|e| not_found_as(e, "user", "no such user"))?;
    }
    let mut fields = FieldMap::new();
    fields.insert("author_name".to_owned(), Value::String(name.to_owned()));
    fields.insert("body".to_owned(), Value::String(body.to_owned()));
    // The `@vectorize` source, so moderation search sees it.
    fields.insert("plaintext".to_owned(), Value::String(body.to_owned()));
    for (field, value) in [
        ("author_email", email),
        ("author_url", url),
        ("author_ip", ip),
    ] {
        if let Some(value) = value {
            fields.insert(field.to_owned(), Value::String(value.to_owned()));
        }
    }
    Ok(fields)
}

/// A missing referenced object is the caller's mistake (400 on `field`); any other store
/// error stays what it is.
fn not_found_as(
    e: ferropress_core::error::CoreError,
    field: &'static str,
    msg: &str,
) -> AdminError {
    match e {
        ferropress_core::error::CoreError::NotFound { .. } => {
            AdminError::BadRequest(msg.to_owned()).on_field(field)
        }
        other => other.into(),
    }
}
