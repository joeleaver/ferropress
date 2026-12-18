//! Post tools. Each one calls [`crate::admin::posts::service`], the code the admin's
//! post editor runs, as the token's user: a Contributor edits only their own drafts,
//! an Author publishes only their own posts, an Editor acts on anyone's.

use axum::http::request::Parts;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::CallToolResult;
use rmcp::schemars::{self, JsonSchema};
use rmcp::{ErrorData, handler::server::tool::Extension, tool, tool_router};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::AppState;
use crate::admin::posts::{CreateRequest, SaveRequest, SaveResponse, service};
use crate::admin::publish_date::DateEdit;
use crate::admin::{AdminError, AuthedUser};

use super::FerropressMcp;
use super::content::{ContentInput, with_body};
use super::edit::{ById, NewTerm, PublishArgs, ScheduleArgs, date_edit, featured_edit};
use super::reply::{caller, reply};

/// `create_post` arguments.
#[derive(Debug, Deserialize, JsonSchema)]
pub(super) struct CreatePost {
    /// The title.
    pub title: String,
    /// The permalink slug; absent derives it from the title.
    #[serde(default)]
    pub slug: Option<String>,
    /// The body (absent: an empty post).
    #[serde(flatten)]
    pub content: ContentInput,
    /// A hand-written summary, plain text (at most 1000 characters). Listings, feeds and
    /// the meta description use it; without one they use the start of the body.
    #[serde(default)]
    pub excerpt: Option<String>,
    /// Whether the post takes new comments; absent means open. With `false`, visitors
    /// can't comment or reply, and its approved comments still show.
    #[serde(default)]
    pub comments_open: Option<bool>,
    /// "draft" (the default), "pending" (submit for review), or "published".
    #[serde(default)]
    pub status: Option<String>,
    /// A publish date, wall-clock in the site's time zone (YYYY-MM-DDTHH:MM:SS); with
    /// status "published", a future date schedules the post.
    #[serde(default)]
    pub publish_date: Option<String>,
    /// The featured image's Media id.
    #[serde(default)]
    pub featured_media: Option<u64>,
    /// Term ids (categories, tags) to assign, from list_terms or create_term.
    #[serde(default)]
    pub terms: Option<Vec<u64>>,
    /// New tags to create (or reuse by name) and assign.
    #[serde(default)]
    pub new_terms: Option<Vec<NewTerm>>,
}

/// `update_post` arguments: every field but `id` is optional, and an absent one is
/// left as it is.
#[derive(Debug, Default, Deserialize, JsonSchema)]
pub(super) struct UpdatePost {
    /// The post's id.
    pub id: u64,
    /// A new title.
    #[serde(default)]
    pub title: Option<String>,
    /// A new permalink slug (the old URL then redirects to the new one).
    #[serde(default)]
    pub slug: Option<String>,
    /// A new body (replaces the whole body).
    #[serde(flatten)]
    pub content: ContentInput,
    /// A new excerpt (plain text, at most 1000 characters); "" removes it.
    #[serde(default)]
    pub excerpt: Option<String>,
    /// `false` closes comments on the post, `true` reopens them. Approved comments stay
    /// visible either way.
    #[serde(default)]
    pub comments_open: Option<bool>,
    /// A new status: draft, pending, published or private. Prefer the publish /
    /// schedule / unpublish tools, which say what they do; the trash has its own
    /// tools (delete_post, restore_post, delete_post_permanently).
    #[serde(default)]
    pub status: Option<String>,
    /// A new publish date (wall-clock, site time zone, YYYY-MM-DDTHH:MM:SS).
    #[serde(default)]
    pub publish_date: Option<String>,
    /// Remove the publish date ("publish immediately").
    #[serde(default)]
    pub clear_publish_date: bool,
    /// A new featured image (Media id).
    #[serde(default)]
    pub featured_media: Option<u64>,
    /// Remove the featured image.
    #[serde(default)]
    pub clear_featured_media: bool,
    /// The complete set of term ids the post should have, from list_terms or
    /// create_term (replaces the current set; `[]` clears). Absent leaves the terms
    /// alone.
    #[serde(default)]
    pub terms: Option<Vec<u64>>,
    /// New tags to create (or reuse by name) and add.
    #[serde(default)]
    pub new_terms: Option<Vec<NewTerm>>,
}

#[tool_router(router = posts_router, vis = "pub(super)")]
impl FerropressMcp {
    #[tool(
        description = "List the posts you can edit (all posts for an Editor or Administrator; your own otherwise), newest first: id, title, slug, status, last change, featured image.",
        annotations(read_only_hint = true)
    )]
    async fn list_posts(
        &self,
        Extension(parts): Extension<Parts>,
    ) -> Result<CallToolResult, ErrorData> {
        let who = caller(&parts)?;
        reply(
            service::list(&self.state, &who)
                .await
                .map(|posts| json!({ "posts": posts })),
        )
    }

    #[tool(
        description = "Get one post: its fields, terms, publish date and its body as Markdown and as block-tree JSON (content.markdown_complete says whether the Markdown holds everything).",
        annotations(read_only_hint = true)
    )]
    async fn get_post(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(ById { id }): Parameters<ById>,
    ) -> Result<CallToolResult, ErrorData> {
        let who = caller(&parts)?;
        reply(get(&self.state, &who, id).await)
    }

    #[tool(
        description = "Create a post (a draft unless you give a status). The body is Markdown (`markdown`) or block-tree JSON (`block_tree`). Answers the new id, slug and status."
    )]
    async fn create_post(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(args): Parameters<CreatePost>,
    ) -> Result<CallToolResult, ErrorData> {
        let who = caller(&parts)?;
        reply(create(&self.state, &who, args).await)
    }

    #[tool(
        description = "Change a post: only the fields you give change. A new body replaces the whole body."
    )]
    async fn update_post(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(args): Parameters<UpdatePost>,
    ) -> Result<CallToolResult, ErrorData> {
        let who = caller(&parts)?;
        reply(update(&self.state, &who, args).await)
    }

    #[tool(
        description = "Publish a post: now, at its existing date, or at `publish_date` (a future date schedules it). Needs publish rights over the post."
    )]
    async fn publish_post(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(args): Parameters<PublishArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        let who = caller(&parts)?;
        let edit = UpdatePost {
            id: args.id,
            status: Some("published".to_owned()),
            publish_date: args.publish_date,
            ..UpdatePost::default()
        };
        reply(update(&self.state, &who, edit).await)
    }

    #[tool(
        description = "Schedule a post to go live at `publish_date`. Needs publish rights over the post."
    )]
    async fn schedule_post(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(args): Parameters<ScheduleArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        let who = caller(&parts)?;
        let edit = UpdatePost {
            id: args.id,
            status: Some("published".to_owned()),
            publish_date: Some(args.publish_date),
            ..UpdatePost::default()
        };
        reply(update(&self.state, &who, edit).await)
    }

    #[tool(
        description = "Unpublish a post (published, scheduled or private) back to a draft. Needs publish rights over the post."
    )]
    async fn unpublish_post(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(ById { id }): Parameters<ById>,
    ) -> Result<CallToolResult, ErrorData> {
        let who = caller(&parts)?;
        reply(update(&self.state, &who, status_edit(id, "draft")).await)
    }

    #[tool(
        description = "Move a post to the trash: it leaves the site, and everything about it is kept. restore_post brings it back as a draft; delete_post_permanently removes it for good. A published, scheduled or private post needs publish rights over it.",
        annotations(destructive_hint = true)
    )]
    async fn delete_post(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(ById { id }): Parameters<ById>,
    ) -> Result<CallToolResult, ErrorData> {
        let who = caller(&parts)?;
        reply(service::trash(&self.state, &who, id).await)
    }

    #[tool(
        description = "List the posts in the trash that you can edit, the most recently trashed first: the same fields as list_posts, plus trashed_at.",
        annotations(read_only_hint = true)
    )]
    async fn list_trashed_posts(
        &self,
        Extension(parts): Extension<Parts>,
    ) -> Result<CallToolResult, ErrorData> {
        let who = caller(&parts)?;
        reply(
            service::list_trash(&self.state, &who)
                .await
                .map(|posts| json!({ "posts": posts })),
        )
    }

    #[tool(
        description = "Bring a post back from the trash. It comes back as a draft, with its body, slug and settings as they were; publish it again to put it back on the site."
    )]
    async fn restore_post(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(ById { id }): Parameters<ById>,
    ) -> Result<CallToolResult, ErrorData> {
        let who = caller(&parts)?;
        reply(service::restore(&self.state, &who, id).await)
    }

    #[tool(
        description = "Delete a post in the trash for good, with its comments and revisions. This can't be undone. Only a post already in the trash (delete_post) can be deleted. One a menu item, a plugin setting or a widget still links to is refused until that link is removed (the error lists where). Its id is never given to anything else, so a link to it written later resolves to nothing. A post that was ever published needs publish rights over it.",
        annotations(destructive_hint = true)
    )]
    async fn delete_post_permanently(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(ById { id }): Parameters<ById>,
    ) -> Result<CallToolResult, ErrorData> {
        let who = caller(&parts)?;
        reply(service::delete_permanently(&self.state, &who, id).await)
    }
}

/// A post with its body in both forms.
async fn get(state: &AppState, who: &AuthedUser, id: u64) -> Result<Value, AdminError> {
    let detail = service::get(state, who, id).await?;
    let value = serde_json::to_value(detail).map_err(|e| AdminError::Internal(e.into()))?;
    Ok(with_body(value))
}

async fn create(
    state: &AppState,
    who: &AuthedUser,
    args: CreatePost,
) -> Result<crate::admin::posts::CreateResponse, AdminError> {
    let block_tree = match args.content.into_tree_json()? {
        Some(tree) => tree,
        None => empty_tree()?,
    };
    let request = CreateRequest {
        title: args.title,
        slug: args.slug.unwrap_or_default(),
        status: args.status,
        block_tree,
        excerpt: args.excerpt,
        comments_open: args.comments_open,
        featured_media: args.featured_media,
        terms: args.terms,
        new_terms: args
            .new_terms
            .map(|terms| terms.into_iter().map(Into::into).collect()),
        publish_date: args.publish_date.map_or(DateEdit::Keep, DateEdit::At),
    };
    service::create(state, who, request).await
}

/// Apply a partial edit: read the post as the editor would load it (the same access
/// check), overlay what the edit gives, and save it through the editor's save.
async fn update(
    state: &AppState,
    who: &AuthedUser,
    edit: UpdatePost,
) -> Result<SaveResponse, AdminError> {
    let current = service::get(state, who, edit.id).await?;
    let block_tree = match edit.content.into_tree_json()? {
        Some(tree) => tree,
        None => current.block_tree,
    };
    let featured_media = featured_edit(
        edit.featured_media,
        edit.clear_featured_media,
        current.featured_media.map(|media| media.id),
    )?;
    let request = SaveRequest {
        title: edit.title.unwrap_or(current.title),
        slug: edit.slug.unwrap_or(current.slug),
        status: edit.status.unwrap_or(current.status),
        block_tree,
        excerpt: edit.excerpt,
        comments_open: edit.comments_open,
        featured_media,
        terms: edit.terms,
        new_terms: edit
            .new_terms
            .map(|terms| terms.into_iter().map(Into::into).collect()),
        publish_date: date_edit(edit.publish_date, edit.clear_publish_date)?,
    };
    service::save(state, who, edit.id, request).await
}

fn status_edit(id: u64, status: &str) -> UpdatePost {
    UpdatePost {
        id,
        status: Some(status.to_owned()),
        ..UpdatePost::default()
    }
}

/// An empty body, for a post created without one.
pub(super) fn empty_tree() -> Result<Value, AdminError> {
    ferropress_core::block::BlockTree::from_blocks(Vec::new())
        .to_json_value()
        .map_err(AdminError::Internal)
}
