//! Redirect tools. Each one calls [`crate::admin::redirects::service`], the code the
//! admin's Redirects screen runs, as the token's user (`ManageRedirects`:
//! Administrators). Every rule (the field shapes, loops, a source the site or content
//! already answers, a source another redirect already has) is that service's, so a
//! refusal here reads exactly as it does in the admin.

use axum::http::request::Parts;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::CallToolResult;
use rmcp::schemars::{self, JsonSchema};
use rmcp::{ErrorData, handler::server::tool::Extension, tool, tool_router};
use serde::Deserialize;
use serde_json::json;

use crate::admin::redirects::service::{self, RedirectInput, RedirectPatch};

use super::FerropressMcp;
use super::edit::ById;
use super::reply::{caller, reply};

/// `create_redirect` arguments.
#[derive(Debug, Deserialize, JsonSchema)]
pub(super) struct CreateRedirect {
    /// The path visitors arrive at on this site, starting with `/` (e.g. "/old-post").
    /// Only the path: no domain, `?query` or `#fragment`. A trailing `/` is dropped and
    /// percent-escapes are decoded once, so write a space as `%20`, a `%` as `%25`, and a
    /// `?` or `#` that belongs to the path as `%3F` or `%23`. A path as list_redirects shows
    /// it may be sent back unchanged. Not the home page `/`.
    pub from_path: String,
    /// Where to send them: a path on this site (e.g. "/new-post", may carry a `?query`
    /// or `#fragment`; its path is read like from_path's) or a full `http://` /
    /// `https://` URL on another site.
    pub to_path: String,
    /// 301 (moved permanently, the default), 302 (found), 307 (temporary redirect) or
    /// 308 (permanent redirect).
    #[serde(default)]
    pub status_code: Option<u32>,
}

/// `update_redirect` arguments.
#[derive(Debug, Deserialize, JsonSchema)]
pub(super) struct UpdateRedirect {
    /// The redirect's id, from list_redirects or create_redirect.
    pub id: u64,
    /// A new source path (same rules as create_redirect's). Omit to keep it.
    #[serde(default)]
    pub from_path: Option<String>,
    /// A new destination (same rules as create_redirect's). Omit to keep it.
    #[serde(default)]
    pub to_path: Option<String>,
    /// A new status: 301, 302, 307 or 308. Omit to keep it.
    #[serde(default)]
    pub status_code: Option<u32>,
}

#[tool_router(router = redirects_router, vis = "pub(super)")]
impl FerropressMcp {
    #[tool(
        description = "List every redirect on the site, sorted by from_path. Each has an `id` (what update_redirect and delete_redirect take), `from_path` (where visitors arrive, no trailing /), `to_path` (where they are sent: a path here, with any ?query or #fragment, or an http(s) URL), `status_code` (301/302/307/308) and `origin`: \"manual\" (added by an administrator; no post or page can take its path until it is deleted) or \"auto\" (recorded when a post or page moved; content that takes its path again retires it). Paths are shown with each %, space, ? and # that belongs to the path escaped (\"/my%20old%20page\", \"/x%3Fy\"); other characters, accented ones included, as themselves. A path sent back to create_redirect or update_redirect exactly as shown is the same path. Administrators only.",
        annotations(read_only_hint = true)
    )]
    async fn list_redirects(
        &self,
        Extension(parts): Extension<Parts>,
    ) -> Result<CallToolResult, ErrorData> {
        let who = caller(&parts)?;
        reply(
            service::list(&self.state, &who)
                .await
                .map(|redirects| json!({ "redirects": redirects })),
        )
    }

    #[tool(
        description = "Add a redirect: visitors to from_path are sent to to_path with status_code (default 301). It takes effect on the public site at once. Refused (with the field named) when the path is malformed, when the site itself answers from_path (feeds, sitemap, media, admin, the home page's listing, a category or tag archive), when a post or page in any status uses it, when another redirect already starts there (edit that one with update_redirect), or when it would loop back to itself through other redirects. Answers the redirect as stored, with its id; it is \"manual\". Administrators only."
    )]
    async fn create_redirect(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(args): Parameters<CreateRedirect>,
    ) -> Result<CallToolResult, ErrorData> {
        let who = caller(&parts)?;
        let input = RedirectInput {
            from_path: args.from_path,
            to_path: args.to_path,
            status_code: args.status_code,
        };
        reply(service::create(&self.state, &who, input).await)
    }

    #[tool(
        description = "Change a redirect (id from list_redirects): give only the fields to change (at least one); the others are kept. The result must pass every rule create_redirect checks. An \"auto\" redirect becomes \"manual\" once changed here. Answers the redirect as stored. Administrators only."
    )]
    async fn update_redirect(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(args): Parameters<UpdateRedirect>,
    ) -> Result<CallToolResult, ErrorData> {
        let who = caller(&parts)?;
        let patch = RedirectPatch {
            from_path: args.from_path,
            to_path: args.to_path,
            status_code: args.status_code,
        };
        reply(service::patch(&self.state, &who, args.id, patch).await)
    }

    #[tool(
        description = "Delete a redirect for good (id from list_redirects), \"auto\" ones included: its from_path stops redirecting at once. Administrators only.",
        annotations(destructive_hint = true)
    )]
    async fn delete_redirect(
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
