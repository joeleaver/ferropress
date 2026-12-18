//! Page tools. Each one calls [`crate::admin::pages::service`], the code the admin's
//! page editor runs, as the token's user. Pages nest: a page's URL is its parent's
//! path plus its own slug, and moving one redirects its old URL (and its subtree's).

use axum::http::request::Parts;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::CallToolResult;
use rmcp::schemars::{self, JsonSchema};
use rmcp::{ErrorData, handler::server::tool::Extension, tool, tool_router};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::AppState;
use crate::admin::pages::{CreateRequest, CreateResponse, SaveRequest, SaveResponse, service};
use crate::admin::publish_date::DateEdit;
use crate::admin::{AdminError, AuthedUser};

use super::FerropressMcp;
use super::content::{ContentInput, with_body};
use super::edit::{ById, PublishArgs, ScheduleArgs, both, date_edit, featured_edit};
use super::posts::empty_tree;
use super::reply::{caller, reply};

/// `create_page` arguments.
#[derive(Debug, Deserialize, JsonSchema)]
pub(super) struct CreatePage {
    /// The title.
    pub title: String,
    /// The page's own path segment; absent derives it from the title.
    #[serde(default)]
    pub slug: Option<String>,
    /// The body (absent: an empty page).
    #[serde(flatten)]
    pub content: ContentInput,
    /// A hand-written summary, plain text (at most 1000 characters). Listings, feeds and
    /// the meta description use it; without one they use the start of the body.
    #[serde(default)]
    pub excerpt: Option<String>,
    /// Whether the page takes new comments; absent means open. With `false`, visitors
    /// can't comment or reply, and its approved comments still show.
    #[serde(default)]
    pub comments_open: Option<bool>,
    /// "draft" (the default), "pending" (submit for review), or "published".
    #[serde(default)]
    pub status: Option<String>,
    /// A publish date, wall-clock in the site's time zone (YYYY-MM-DDTHH:MM:SS); with
    /// status "published", a future date schedules the page.
    #[serde(default)]
    pub publish_date: Option<String>,
    /// The parent page's id (absent: a top-level page).
    #[serde(default)]
    pub parent: Option<u64>,
    /// Ordering among its siblings (default 0).
    #[serde(default)]
    pub menu_order: i32,
    /// A page template's value from list_page_templates (absent: the default).
    #[serde(default)]
    pub template: Option<String>,
    /// The featured image's Media id.
    #[serde(default)]
    pub featured_media: Option<u64>,
}

/// `update_page` arguments: every field but `id` is optional, and an absent one is
/// left as it is.
#[derive(Debug, Default, Deserialize, JsonSchema)]
pub(super) struct UpdatePage {
    /// The page's id.
    pub id: u64,
    /// A new title.
    #[serde(default)]
    pub title: Option<String>,
    /// A new slug (the old URL, and every descendant's, then redirects).
    #[serde(default)]
    pub slug: Option<String>,
    /// A new body (replaces the whole body).
    #[serde(flatten)]
    pub content: ContentInput,
    /// A new excerpt (plain text, at most 1000 characters); "" removes it.
    #[serde(default)]
    pub excerpt: Option<String>,
    /// `false` closes comments on the page, `true` reopens them. Approved comments stay
    /// visible either way.
    #[serde(default)]
    pub comments_open: Option<bool>,
    /// A new status: draft, pending, published or private. Prefer the publish /
    /// schedule / unpublish tools, which say what they do; the trash has its own
    /// tools (delete_page, restore_page, delete_page_permanently).
    #[serde(default)]
    pub status: Option<String>,
    /// A new publish date (wall-clock, site time zone, YYYY-MM-DDTHH:MM:SS).
    #[serde(default)]
    pub publish_date: Option<String>,
    /// Remove the publish date ("publish immediately").
    #[serde(default)]
    pub clear_publish_date: bool,
    /// A new parent page id (moves the page and its subtree).
    #[serde(default)]
    pub parent: Option<u64>,
    /// Make it a top-level page.
    #[serde(default)]
    pub top_level: bool,
    /// A new sibling order.
    #[serde(default)]
    pub menu_order: Option<i32>,
    /// A new template value from list_page_templates ("" for the default).
    #[serde(default)]
    pub template: Option<String>,
    /// A new featured image (Media id).
    #[serde(default)]
    pub featured_media: Option<u64>,
    /// Remove the featured image.
    #[serde(default)]
    pub clear_featured_media: bool,
}

#[tool_router(router = pages_router, vis = "pub(super)")]
impl FerropressMcp {
    #[tool(
        description = "List the pages you can edit as a tree: id, title, slug, full path, status, parent, depth, sibling order.",
        annotations(read_only_hint = true)
    )]
    async fn list_pages(
        &self,
        Extension(parts): Extension<Parts>,
    ) -> Result<CallToolResult, ErrorData> {
        let who = caller(&parts)?;
        reply(
            service::list(&self.state, &who)
                .await
                .map(|pages| json!({ "pages": pages })),
        )
    }

    #[tool(
        description = "List the page templates the active theme offers (value and label): \"\" (Default), \"page-wide\" (Full width), then the theme's own (\"page-<name>\"), for create_page / update_page `template`. get_page's template_unavailable says when a page's template is not one of them (it then renders with the default).",
        annotations(read_only_hint = true)
    )]
    async fn list_page_templates(
        &self,
        Extension(parts): Extension<Parts>,
    ) -> Result<CallToolResult, ErrorData> {
        let who = caller(&parts)?;
        reply(
            service::templates(&self.state, &who)
                .map(|templates| json!({ "templates": templates })),
        )
    }

    #[tool(
        description = "Get one page: its fields, place in the tree, publish date, and its body as Markdown and as block-tree JSON (content.markdown_complete says whether the Markdown holds everything).",
        annotations(read_only_hint = true)
    )]
    async fn get_page(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(ById { id }): Parameters<ById>,
    ) -> Result<CallToolResult, ErrorData> {
        let who = caller(&parts)?;
        reply(get(&self.state, &who, id).await)
    }

    #[tool(
        description = "Create a page (a draft unless you give a status), optionally under a parent. The body is Markdown (`markdown`) or block-tree JSON (`block_tree`). Answers the new id, slug, path and status."
    )]
    async fn create_page(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(args): Parameters<CreatePage>,
    ) -> Result<CallToolResult, ErrorData> {
        let who = caller(&parts)?;
        reply(create(&self.state, &who, args).await)
    }

    #[tool(
        description = "Change a page: only the fields you give change. A new body replaces the whole body; a new slug or parent moves its URL (and its subtree's) and redirects the old ones."
    )]
    async fn update_page(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(args): Parameters<UpdatePage>,
    ) -> Result<CallToolResult, ErrorData> {
        let who = caller(&parts)?;
        reply(update(&self.state, &who, args).await)
    }

    #[tool(
        description = "Publish a page: now, at its existing date, or at `publish_date` (a future date schedules it). Needs publish rights over the page."
    )]
    async fn publish_page(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(args): Parameters<PublishArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        let who = caller(&parts)?;
        let edit = UpdatePage {
            id: args.id,
            status: Some("published".to_owned()),
            publish_date: args.publish_date,
            ..UpdatePage::default()
        };
        reply(update(&self.state, &who, edit).await)
    }

    #[tool(
        description = "Schedule a page to go live at `publish_date`. Needs publish rights over the page."
    )]
    async fn schedule_page(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(args): Parameters<ScheduleArgs>,
    ) -> Result<CallToolResult, ErrorData> {
        let who = caller(&parts)?;
        let edit = UpdatePage {
            id: args.id,
            status: Some("published".to_owned()),
            publish_date: Some(args.publish_date),
            ..UpdatePage::default()
        };
        reply(update(&self.state, &who, edit).await)
    }

    #[tool(
        description = "Unpublish a page (published, scheduled or private) back to a draft. Needs publish rights over the page."
    )]
    async fn unpublish_page(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(ById { id }): Parameters<ById>,
    ) -> Result<CallToolResult, ErrorData> {
        let who = caller(&parts)?;
        reply(update(&self.state, &who, status_edit(id, "draft")).await)
    }

    #[tool(
        description = "Move a page to the trash: it leaves the site, and everything about it is kept. restore_page brings it back as a draft; delete_page_permanently removes it for good. Its child pages stay where they are. A published, scheduled or private page needs publish rights over it. get_page's is_front_page (it is the homepage: the site shows the latest posts once it is gone), is_posts_page (it is the posts page, reading.page_for_posts: the post listing has no address once it is gone, until another posts page is chosen or this one is published again) and live_children (published child pages that stay live under its address) say what trashing it leaves behind.",
        annotations(destructive_hint = true)
    )]
    async fn delete_page(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(ById { id }): Parameters<ById>,
    ) -> Result<CallToolResult, ErrorData> {
        let who = caller(&parts)?;
        reply(service::trash(&self.state, &who, id).await)
    }

    #[tool(
        description = "List the pages in the trash that you can edit, the most recently trashed first: the same fields as list_pages, plus trashed_at.",
        annotations(read_only_hint = true)
    )]
    async fn list_trashed_pages(
        &self,
        Extension(parts): Extension<Parts>,
    ) -> Result<CallToolResult, ErrorData> {
        let who = caller(&parts)?;
        reply(
            service::list_trash(&self.state, &who)
                .await
                .map(|pages| json!({ "pages": pages })),
        )
    }

    #[tool(
        description = "Bring a page back from the trash. It comes back as a draft, with its body, slug and settings as they were; publish it again to put it back on the site."
    )]
    async fn restore_page(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(ById { id }): Parameters<ById>,
    ) -> Result<CallToolResult, ErrorData> {
        let who = caller(&parts)?;
        reply(service::restore(&self.state, &who, id).await)
    }

    #[tool(
        description = "Delete a page in the trash for good, with its comments and revisions. This can't be undone. Only a page already in the trash (delete_page) can be deleted. A page with child pages is refused until they are moved or deleted, and so is one a menu item, a site or plugin setting or a widget still links to (the error lists where). Its id is never given to anything else, so a link to it written later resolves to nothing. A page that was ever published needs publish rights over it.",
        annotations(destructive_hint = true)
    )]
    async fn delete_page_permanently(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(ById { id }): Parameters<ById>,
    ) -> Result<CallToolResult, ErrorData> {
        let who = caller(&parts)?;
        reply(service::delete_permanently(&self.state, &who, id).await)
    }
}

/// A page with its body in both forms.
async fn get(state: &AppState, who: &AuthedUser, id: u64) -> Result<Value, AdminError> {
    let detail = service::get(state, who, id).await?;
    let value = serde_json::to_value(detail).map_err(|e| AdminError::Internal(e.into()))?;
    Ok(with_body(value))
}

async fn create(
    state: &AppState,
    who: &AuthedUser,
    args: CreatePage,
) -> Result<CreateResponse, AdminError> {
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
        parent: args.parent,
        menu_order: args.menu_order,
        template: args.template,
        publish_date: args.publish_date.map_or(DateEdit::Keep, DateEdit::At),
    };
    service::create(state, who, request).await
}

/// Apply a partial edit: read the page as the editor would load it (the same access
/// check), overlay what the edit gives, and save it through the editor's save.
async fn update(
    state: &AppState,
    who: &AuthedUser,
    edit: UpdatePage,
) -> Result<SaveResponse, AdminError> {
    if edit.top_level && edit.parent.is_some() {
        return Err(both("parent", "top_level"));
    }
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
    let parent = if edit.top_level {
        None
    } else {
        edit.parent.or(current.parent)
    };
    let request = SaveRequest {
        title: edit.title.unwrap_or(current.title),
        slug: edit.slug.unwrap_or(current.slug),
        status: edit.status.unwrap_or(current.status),
        block_tree,
        excerpt: edit.excerpt,
        comments_open: edit.comments_open,
        featured_media,
        parent,
        menu_order: edit.menu_order.unwrap_or(current.menu_order),
        template: edit.template.or(current.template),
        publish_date: date_edit(edit.publish_date, edit.clear_publish_date)?,
    };
    service::save(state, who, edit.id, request).await
}

fn status_edit(id: u64, status: &str) -> UpdatePage {
    UpdatePage {
        id,
        status: Some(status.to_owned()),
        ..UpdatePage::default()
    }
}
