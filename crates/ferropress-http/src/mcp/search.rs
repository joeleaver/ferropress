//! The search tool: the site's keyword search, as a visitor gets it at `/?s=words`
//! ([`ferropress_serve::search`]). It finds only published posts and pages, whatever the
//! token's role: drafts and other unpublished entries are listed with `list_posts` and
//! `list_pages`.

use axum::http::request::Parts;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::CallToolResult;
use rmcp::schemars::{self, JsonSchema};
use rmcp::{ErrorData, handler::server::tool::Extension, tool, tool_router};
use serde::{Deserialize, Serialize};
use serde_json::json;

use ferropress_core::value::datetime_to_rfc3339;
use ferropress_serve::search::{MAX_RESULTS, Query, SearchError};

use super::FerropressMcp;
use super::reply::{caller, reply};

/// How many results `search_content` gives when `limit` is left out.
const DEFAULT_LIMIT: usize = 20;

/// `search_content` arguments.
#[derive(Debug, Deserialize, JsonSchema)]
pub(super) struct SearchContent {
    /// The words to search for, as a visitor types them (at most 200 characters are read,
    /// and the first 8 distinct words). Every word must match a title or the text; a word
    /// of 3 or more letters also matches the words it begins (`garden` finds
    /// "gardening"); case and accents are ignored.
    pub query: String,
    /// How many results to give, best first: 1 to 100. Defaults to 20.
    #[serde(default)]
    pub limit: Option<usize>,
}

/// `search_content`'s answer.
#[derive(Serialize)]
struct Found {
    /// The words searched for, as read.
    query: String,
    /// The words matched, folded as the index holds them.
    words: Vec<String>,
    /// How many published entries match in all.
    total: usize,
    results: Vec<Result>,
}

/// One entry found.
#[derive(Serialize)]
struct Result {
    /// `post` or `page`: get_post or get_page with `id` reads it.
    kind: &'static str,
    id: u64,
    title: String,
    /// Its public path (`/hello-world`, `/about/team`; `/` for the front page),
    /// percent-encoded.
    url: String,
    /// Its excerpt, else the start of its text.
    excerpt: String,
    /// When it was published (RFC 3339), when it has a date.
    #[serde(skip_serializing_if = "Option::is_none")]
    published_at: Option<String>,
}

#[tool_router(router = search_router, vis = "pub(super)")]
impl FerropressMcp {
    #[tool(
        description = "Search the site's published posts and pages by keyword, as a visitor does at /?s=words: every word must match a title or the text, a word of 3 or more letters also matches the words it begins, case and accents are ignored, and title matches rank first. Answers `total` (all matches) and the best `limit` results (default 20, at most 100), each with its `kind` (post or page) and `id` for get_post / get_page. Drafts, scheduled, private and trashed entries are never found; list_posts and list_pages list those.",
        annotations(read_only_hint = true)
    )]
    async fn search_content(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(SearchContent { query, limit }): Parameters<SearchContent>,
    ) -> std::result::Result<CallToolResult, ErrorData> {
        caller(&parts)?;
        let limit = limit.unwrap_or(DEFAULT_LIMIT);
        if !(1..=MAX_RESULTS).contains(&limit) {
            return Ok(CallToolResult::structured_error(json!({
                "error": "invalid_input",
                "field": "limit",
                "message": format!("`limit` must be 1 to {MAX_RESULTS}"),
            })));
        }
        let query = Query::parse(&query);
        let ranked = match self.state.search_index.search(&query).await {
            Ok(ranked) => ranked,
            Err(SearchError::Busy) => {
                return Ok(CallToolResult::structured_error(json!({
                    "error": "busy",
                    "message": "the server is answering as many searches as it will at once; try again in a few seconds",
                })));
            }
            Err(SearchError::Failed(cause)) => {
                tracing::error!(%cause, "keyword search failed");
                return Err(ErrorData::internal_error("the search failed", None));
            }
        };
        let front_page_id = self.state.settings.current().front_page_id;
        let results = ranked
            .hits
            .into_iter()
            .take(limit)
            .map(|hit| Result {
                kind: hit.key.kind.as_str(),
                id: hit.key.id,
                url: ferropress_core::encode_path(hit.public_path(front_page_id)),
                excerpt: hit.shown.default_excerpt(),
                title: hit.shown.title,
                published_at: hit.shown.published_at.and_then(datetime_to_rfc3339),
            })
            .collect();
        reply(Ok::<_, crate::admin::AdminError>(Found {
            query: query.text,
            words: query.words,
            total: ranked.total,
            results,
        }))
    }
}
