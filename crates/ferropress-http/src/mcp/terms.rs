//! Category and tag tools. Each one calls [`crate::admin::terms::service`], the code
//! the admin's Categories / Tags screens run, as the token's user: anyone who can
//! edit content reads the vocabulary; creating, changing and deleting terms needs
//! `ManageTerms` (Editors and Administrators).
//!
//! A term's id is the same id a post's `terms` take (create_post / update_post) and
//! a post's `terms` list answers (get_post), so the tools line up both ways.

use axum::http::request::Parts;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::CallToolResult;
use rmcp::schemars::{self, JsonSchema};
use rmcp::{ErrorData, handler::server::tool::Extension, tool, tool_router};
use serde::Deserialize;
use serde_json::json;

use crate::AppState;
use crate::admin::terms::{CreateTermRequest, ListTermsQuery, TermRef, UpdateTermRequest, service};
use crate::admin::{AdminError, AuthedUser};

use super::FerropressMcp;
use super::edit::{ById, both};
use super::reply::{caller, reply};

/// `list_terms` arguments.
#[derive(Debug, Deserialize, JsonSchema)]
pub(super) struct ListTerms {
    /// The taxonomy's key, from list_taxonomies (e.g. "category" or "tag").
    pub taxonomy: String,
    /// Only terms whose name or slug contains this text, ignoring case and accents
    /// (`cafe` finds `Café`; `C#` finds no `C++` by its name), and the term whose slug is
    /// the one this text makes (the tag a new tag of this name would reuse). Meant
    /// for flat taxonomies: in a hierarchical one a matching child is listed without
    /// its parent row.
    #[serde(default)]
    pub q: Option<String>,
    /// At most this many terms (1 to 200); `truncated` then says whether more matched.
    /// Absent: every matching term.
    #[serde(default)]
    pub limit: Option<usize>,
    /// Count each term's published posts (default true). False is faster on a large
    /// site and answers every `count` as 0.
    #[serde(default = "yes")]
    pub counts: bool,
}

fn yes() -> bool {
    true
}

/// `create_term` arguments.
#[derive(Debug, Deserialize, JsonSchema)]
pub(super) struct CreateTerm {
    /// The taxonomy's key, from list_taxonomies (e.g. "category" or "tag").
    pub taxonomy: String,
    /// The display name.
    pub name: String,
    /// The URL slug, unique among the term's siblings; absent derives it from the name.
    /// "page" and "feed" are reserved.
    #[serde(default)]
    pub slug: Option<String>,
    /// A description (themes may show it on the archive page).
    #[serde(default)]
    pub description: String,
    /// The parent term's id, in the same taxonomy (hierarchical taxonomies only, such
    /// as categories). Absent: a top-level term.
    #[serde(default)]
    pub parent: Option<u64>,
}

/// `update_term` arguments: every field but `id` is optional, and an absent one is
/// left as it is.
#[derive(Debug, Default, Deserialize, JsonSchema)]
pub(super) struct UpdateTerm {
    /// The term's id.
    pub id: u64,
    /// A new display name.
    #[serde(default)]
    pub name: Option<String>,
    /// A new slug. It moves the term's archive URL and its descendants' URLs; each old URL
    /// redirects to the new one (as in the admin).
    #[serde(default)]
    pub slug: Option<String>,
    /// A new description (replaces the old one; "" clears it).
    #[serde(default)]
    pub description: Option<String>,
    /// A new parent term id, in the same taxonomy (hierarchical taxonomies only). It
    /// moves the term and its subtree.
    #[serde(default)]
    pub parent: Option<u64>,
    /// Make it a top-level term (no parent).
    #[serde(default)]
    pub top_level: bool,
    /// The `rev` you last read for this term (from get_term, list_terms or a
    /// create/update answer). If the term has changed since, the update is refused as
    /// a conflict instead of overwriting that change; read it again and re-apply.
    /// Absent: checked against the term as this call reads it.
    #[serde(default)]
    pub expected_rev: Option<i64>,
}

#[tool_router(router = terms_router, vis = "pub(super)")]
impl FerropressMcp {
    #[tool(
        description = "List the site's taxonomies (the vocabularies posts are sorted by, such as categories and tags): id, key (what the term tools take as `taxonomy`), label, hierarchical (whether its terms nest under parents, like categories), multiple (whether a post may hold several of its terms).",
        annotations(read_only_hint = true)
    )]
    async fn list_taxonomies(
        &self,
        Extension(parts): Extension<Parts>,
    ) -> Result<CallToolResult, ErrorData> {
        let who = caller(&parts)?;
        reply(
            service::list_taxonomies(&self.state, &who)
                .await
                .map(|taxonomies| json!({ "taxonomies": taxonomies })),
        )
    }

    #[tool(
        description = "List one taxonomy's terms (categories, tags) as a tree flattened in display order: each term's id (what create_post / update_post take in `terms`), slug, name, description, parent (a term id, or null at the top), depth (0 at the top), count (published posts holding exactly this term) and rev (for update_term's expected_rev). A term's archive page is /{taxonomy}/{ancestor slugs}/{slug}.",
        annotations(read_only_hint = true)
    )]
    async fn list_terms(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(args): Parameters<ListTerms>,
    ) -> Result<CallToolResult, ErrorData> {
        let who = caller(&parts)?;
        let query = ListTermsQuery {
            taxonomy: args.taxonomy,
            counts: (!args.counts).then_some(0),
            q: args.q,
            limit: args.limit,
        };
        reply(service::list(&self.state, &who, &query).await)
    }

    #[tool(
        description = "Get one term by id (a post's `terms` from get_post, or an id from list_terms): its taxonomy key, slug, name, description, parent, depth, count of published posts, rev, and url (its archive page on the site).",
        annotations(read_only_hint = true)
    )]
    async fn get_term(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(ById { id }): Parameters<ById>,
    ) -> Result<CallToolResult, ErrorData> {
        let who = caller(&parts)?;
        reply(service::get(&self.state, &who, id).await)
    }

    #[tool(
        description = "Create a term (a category, tag, or a term of another taxonomy from list_taxonomies), optionally under a parent in a hierarchical taxonomy. Needs the Editor or Administrator role. Answers its id, slug, name, parent and rev. Assign it to posts with create_post / update_post `terms`."
    )]
    async fn create_term(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(args): Parameters<CreateTerm>,
    ) -> Result<CallToolResult, ErrorData> {
        let who = caller(&parts)?;
        let request = CreateTermRequest {
            taxonomy: args.taxonomy,
            name: args.name,
            slug: args.slug,
            description: args.description,
            parent: args.parent,
        };
        reply(service::create(&self.state, &who, &request).await)
    }

    #[tool(
        description = "Change a term: only the fields you give change. A new slug or parent moves its archive URL and its descendants' (each old URL redirects to its new one). Needs the Editor or Administrator role. Answers its id, slug, name, parent and new rev."
    )]
    async fn update_term(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(args): Parameters<UpdateTerm>,
    ) -> Result<CallToolResult, ErrorData> {
        let who = caller(&parts)?;
        reply(update(&self.state, &who, args).await)
    }

    #[tool(
        description = "Delete a term for good. Posts lose it (the posts themselves stay); its child terms move up to its own parent (or to the top). Refused if a moved child would clash with a sibling's slug or land on a post's or page's URL. Needs the Editor or Administrator role.",
        annotations(destructive_hint = true)
    )]
    async fn delete_term(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(ById { id }): Parameters<ById>,
    ) -> Result<CallToolResult, ErrorData> {
        let who = caller(&parts)?;
        reply(
            service::delete(&self.state, &who, id)
                .await
                .map(|()| json!({ "deleted": id })),
        )
    }
}

/// Apply a partial edit: read the term (the same read gate as the admin's list),
/// overlay what the edit gives, and save the full state through the admin's update,
/// guarded by the rev it was read at (or the caller's own) so the overlay can never
/// revert a change made in between.
async fn update(
    state: &AppState,
    who: &AuthedUser,
    edit: UpdateTerm,
) -> Result<TermRef, AdminError> {
    if edit.top_level && edit.parent.is_some() {
        return Err(both("parent", "top_level"));
    }
    let current = service::get(state, who, edit.id).await?;
    let parent = if edit.top_level {
        None
    } else {
        edit.parent.or(current.parent)
    };
    let request = UpdateTermRequest {
        name: edit.name.unwrap_or(current.name),
        slug: edit.slug,
        description: edit.description.unwrap_or(current.description),
        parent,
        expected_rev: Some(edit.expected_rev.unwrap_or(current.rev)),
    };
    service::update(state, who, edit.id, &request).await
}
