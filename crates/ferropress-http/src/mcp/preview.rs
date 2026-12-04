//! Preview tools: render a post or page, in any status, exactly as the admin's
//! Preview button shows it. They call [`crate::admin::preview::service`], the code
//! behind `/admin/preview/…`, as the token's user, with its rule: Editors and up may
//! preview anything, others only their own (anyone else's is not_found, as in the
//! admin).
//!
//! The answer is the preview's HTML document itself, not a link. The admin's preview
//! is a page behind the session cookie, which a token holder doesn't have; a link an
//! agent could open would need a new kind of credential carried in a URL (leakable
//! through logs, history and referrers) for no gain, since the agent wants the
//! rendered output to check, and this is it.

use axum::http::request::Parts;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::CallToolResult;
use rmcp::{ErrorData, handler::server::tool::Extension, tool, tool_router};
use serde_json::json;

use crate::admin::preview::service::{self, Kind};

use super::FerropressMcp;
use super::edit::ById;
use super::reply::{caller, reply};

#[tool_router(router = preview_router, vis = "pub(super)")]
impl FerropressMcp {
    #[tool(
        description = "Preview a post (id from list_posts), in any status including draft: answers `html`, the full HTML page the site's theme renders for it, exactly what the admin's Preview shows (a preview banner and a noindex tag are added). Nothing is published, and the public URL stays unavailable until the post is. Use it to check a draft's rendering before publishing.",
        annotations(read_only_hint = true)
    )]
    async fn preview_post(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(ById { id }): Parameters<ById>,
    ) -> Result<CallToolResult, ErrorData> {
        self.preview(&parts, Kind::Post, id).await
    }

    #[tool(
        description = "Preview a page (id from list_pages), in any status including draft: answers `html`, the full HTML page the site's theme renders for it with its chosen template, exactly what the admin's Preview shows (a preview banner and a noindex tag are added). Nothing is published, and the public URL stays unavailable until the page is.",
        annotations(read_only_hint = true)
    )]
    async fn preview_page(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(ById { id }): Parameters<ById>,
    ) -> Result<CallToolResult, ErrorData> {
        self.preview(&parts, Kind::Page, id).await
    }
}

impl FerropressMcp {
    /// Render item `id` of `kind` as the caller and answer `{ id, html }`.
    async fn preview(
        &self,
        parts: &Parts,
        kind: Kind,
        id: u64,
    ) -> Result<CallToolResult, ErrorData> {
        let who = caller(parts)?;
        reply(
            service::render(&self.state, &who, kind, id)
                .await
                .map(|html| json!({ "id": id, "html": html })),
        )
    }
}
