//! `POST /admin/api/pages`: a new page, from the editor's "New page" flow.

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use ferropress_core::PAGE_TYPE;
use ferropress_core::block::BlockTree;
use ferropress_core::comments_open::COMMENTS_OPEN_FIELD;
use ferropress_core::id_fence::delete_retiring_id;
use ferropress_core::role::Capability;
use ferropress_core::value::{FieldMap, ObjectId, TypeName, Value};
use ferropress_serve::join_page_path;

use super::super::authorship::authorize_author;
use super::super::media_holders::create_content;
use super::super::posts::{ensure_media_exists, initial_status, link_featured};
use super::super::publish_date::{self, DateEdit, PublishDateDto};
use super::super::{AdminError, AuthedUser, OnField, content_ops, terms as term_ops};
use super::hierarchy::resolve_parent_path;
use super::relations::{author_edge, featured_edge, parent_edge};
use super::validate_template;
use crate::AppState;

/// The editor's "New page" payload.
#[derive(Deserialize)]
pub struct CreateRequest {
    pub title: String,
    /// The page's own path segment. Empty or absent = derive it from `title` (see
    /// [`content_ops::resolve_slug`]).
    #[serde(default)]
    pub slug: String,
    #[serde(default)]
    pub status: Option<String>,
    pub block_tree: serde_json::Value,
    /// The excerpt (see [`super::PageDetail::excerpt`]); absent means none.
    #[serde(default)]
    pub excerpt: Option<String>,
    /// Whether it takes comments (see [`super::PageDetail::comments_open`]); absent means open.
    #[serde(default)]
    pub comments_open: Option<bool>,
    #[serde(default)]
    pub featured_media: Option<u64>,
    #[serde(default)]
    pub parent: Option<u64>,
    #[serde(default)]
    pub menu_order: i32,
    #[serde(default)]
    pub template: Option<String>,
    /// The publish date (see [`super::SaveRequest::publish_date`]; absent = none).
    #[serde(default)]
    pub publish_date: DateEdit,
}

#[derive(Serialize)]
pub struct CreateResponse {
    pub id: u64,
    /// The slug the content was saved under — the client's own, or the one derived
    /// from the title when it sent none — so the editor shows what was stored.
    pub slug: String,
    pub created_at: i64,
    pub path: String,
    /// The public address it was saved under (see [`super::PageDetail::permalink`]).
    pub permalink: String,
    /// The status stored: a publish with a future date is `scheduled`.
    pub status: String,
    #[serde(flatten)]
    pub publish: PublishDateDto,
}

/// `POST /admin/api/pages` — create a new page (the editor's "New page" flow). Validates the
/// slug, status, template, and parent (existence + type); computes the page's `path` from the
/// parent chain; enforces cross-entity uniqueness; attributes the page to its creator. Serialized
/// under the hierarchy lock.
pub async fn create(
    state: &AppState,
    who: &AuthedUser,
    body: CreateRequest,
) -> Result<CreateResponse, AdminError> {
    create_by(state, who, body, who.id).await
}

/// [`create`], with `author` as the page's author rather than its creator. Writing in
/// someone else's name needs [`Capability::EditOthersContent`], and publishing it
/// [`Capability::PublishOthersContent`]. An import uses it to keep each page's own author.
pub async fn create_by(
    state: &AppState,
    who: &AuthedUser,
    body: CreateRequest,
    author: ObjectId,
) -> Result<CreateResponse, AdminError> {
    who.require(Capability::EditOwnContent)?;
    authorize_author(state, who, author).await?;

    let slug = content_ops::resolve_slug(&body.slug, &body.title).on_field("slug")?;
    let status = initial_status(body.status.as_deref()).on_field("status")?;
    let date_choice = publish_date::parse_choice(state, &body.publish_date)?;
    let now = state.clock.now_millis();
    let publish = publish_date::resolve(who, Some(author), status, date_choice, None, now)?;
    let status = publish.status;
    publish_date::ensure_schedulable(state, &publish)?;
    if status.is_publish_state() {
        who.require_publish(Some(author))?;
    }
    let tree = BlockTree::from_json_value(body.block_tree.clone())
        .and_then(|tree| tree.validate().map(|()| tree))
        .map_err(|e| AdminError::BadRequest(format!("invalid block tree: {e}")))
        .on_field("block_tree")?;
    let excerpt = content_ops::validate_excerpt(body.excerpt.as_deref().unwrap_or_default())
        .on_field("excerpt")?;
    let template = validate_template(
        &state.theme.page_templates(),
        body.template.as_deref(),
        None,
    )
    .on_field("template")?;
    if let Some(mid) = body.featured_media {
        ensure_media_exists(state, mid)
            .await
            .on_field("featured_media")?;
    }

    // A top-level page published on creation joins every auto-add menu (below, once the hierarchy
    // lock is released). Capture the facts + a title clone before `body.title` is moved into fields.
    let published = status.is_publish_state();
    let is_top_level = body.parent.is_none();
    let title = body.title.clone();

    let hierarchy_guard = state.hierarchy_lock.lock().await;
    // Then the redirect and taxonomy locks, in that order (see `AppState::redirect_lock`,
    // `AppState::taxonomy_lock` and the identical block in `save`).
    let redirect_guard = state.redirect_lock.lock().await;
    let taxonomy_guard = state.taxonomy_lock.lock().await;

    // Validate the parent (no self on create; a fresh page has no id yet) and compute the path.
    let parent_path = resolve_parent_path(state, None, body.parent)
        .await
        .on_field("parent")?;
    let path = join_page_path(parent_path.as_deref(), &slug);
    // A ROOT page must not occupy a reserved URL base (`page`/`feed`).
    content_ops::ensure_unreserved_root(&path).on_field("slug")?;
    content_ops::ensure_unreserved_path(&path).on_field("slug")?;
    if content_ops::is_taken(state, &path, &[]).await? {
        return Err(content_ops::in_use(state, "path", &path, &[])
            .await?
            .on_field("slug"));
    }
    // The reverse archive-path guard (see `save`): a new page must not land on a
    // live term's archive path — the same collision the term side 409s in the
    // other creation order.
    if term_ops::all_term_archive_paths(state)
        .await?
        .contains(&path)
    {
        return Err(AdminError::Conflict(format!(
            "the path {path:?} is already used as a term archive"
        ))
        .on_field("slug"));
    }
    // Nor may it be the source of an administrator's redirect (an automatic one is retired
    // below, once the page exists).
    content_ops::ensure_no_manual_redirect_at(state, &path)
        .await
        .on_field("slug")?;

    let mut fields: FieldMap = FieldMap::new();
    fields.insert("uuid".to_owned(), Value::String(Uuid::now_v7().to_string()));
    fields.insert("slug".to_owned(), Value::String(slug.clone()));
    fields.insert("path".to_owned(), Value::String(path.clone()));
    fields.insert("title".to_owned(), Value::String(body.title));
    // The status and publish date (created straight into Published: that is its
    // first publish, dated now unless a date was chosen).
    publish.write_into(&mut fields);
    fields.insert("block_tree".to_owned(), Value::Json(body.block_tree));
    fields.insert("plaintext".to_owned(), Value::String(tree.plaintext()));
    fields.insert("excerpt".to_owned(), Value::String(excerpt));
    if let Some(open) = body.comments_open {
        fields.insert(COMMENTS_OPEN_FIELD.to_owned(), Value::Bool(open));
    }
    fields.insert("menu_order".to_owned(), Value::I32(body.menu_order));
    fields.insert("template".to_owned(), Value::String(template));
    fields.insert("created_at".to_owned(), Value::DateTime(now));
    fields.insert("updated_at".to_owned(), Value::DateTime(now));

    // The page and its media usage set in one transaction (`media_holders`).
    let id = create_content(state, PAGE_TYPE, fields).await?;

    // Attribute to the author (rollback the orphan on a link failure).
    if let Err(e) = state
        .store
        .link(&author_edge(id), author, FieldMap::new())
        .await
    {
        rollback(state, id).await;
        return Err(e.into());
    }
    // Link the parent (rollback on failure).
    if let Some(pid) = body.parent
        && let Err(e) = state
            .store
            .link(&parent_edge(id), ObjectId(pid), FieldMap::new())
            .await
    {
        rollback(state, id).await;
        return Err(e.into());
    }
    // Attach the featured image if chosen (rollback on failure).
    if let Some(mid) = body.featured_media
        && let Err(e) = link_featured(state, &featured_edge(id), mid).await
    {
        rollback(state, id).await;
        return Err(e);
    }

    // The rest of the create, each step a fault that rolls the page back too: an error
    // never stands for a page that was in fact created. (An automatic redirect a faulted
    // step had already retired stays retired: it was from the path this create was taking,
    // and a redirect is never put back from memory.)
    let finished: Result<(), AdminError> = async {
        // Shadow-guard: a live page now occupies this path → drop any stale automatic 301
        // FROM it.
        content_ops::retire_redirects_at(state, &path).await?;
        publish_date::sync_schedule(state, PAGE_TYPE, id, &publish).await
    }
    .await;
    if let Err(e) = finished {
        rollback(state, id).await;
        return Err(e);
    }

    // Release every lock BEFORE the auto-add hook — it takes `menu_lock` itself, never
    // nested under any of them. A newly-published top-level page joins every auto-add menu.
    drop(taxonomy_guard);
    drop(redirect_guard);
    drop(hierarchy_guard);
    if published && is_top_level {
        super::super::menus::auto_add_top_level_page(state, id.0, &title).await;
    }

    Ok(CreateResponse {
        id: id.0,
        slug,
        created_at: now,
        permalink: content_ops::permalink(PAGE_TYPE, &path),
        path,
        status: status.as_str().to_owned(),
        publish: PublishDateDto::new(state, publish.published_at),
    })
}

/// Delete a just-created page after a follow-up step faulted, so no orphan is left behind
/// and the error answered never stands for a page that exists.
async fn rollback(state: &AppState, id: ObjectId) {
    if let Err(e) = delete_retiring_id(state.store.as_ref(), &TypeName::from(PAGE_TYPE), id).await {
        tracing::error!(error = %e, page_id = id.0, "failed to roll back a just-created page after a fault");
    }
}
