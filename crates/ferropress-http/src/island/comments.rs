//! The **live-comments** island API: list the approved comments on a published
//! page, and accept a new comment (held for moderation).
//!
//! Both endpoints key off the page's **path** (the `slug` param — a flat post slug like
//! `hello`, or a nested page path like `about/team`). It is the path as the page's URL
//! carries it: the island sends the trimmed `location.pathname`, which the browser has
//! percent-encoded (`caf%C3%A9`). It is decoded exactly as the page request was
//! ([`ferropress_core::decode_request_path`], see [`page_key`]), so the thread is always the
//! one of the page that was served, and resolved through
//! [`ferropress_serve::resolve_published_entity`] — the SAME published-Post-then-Page
//! rule the page read path uses. A comment can therefore only ever attach to (or be
//! listed for) content that is actually publicly served; drafts and unknown keys are a
//! clean 404.
//!
//! At `/` the path names nothing, so the island sends the `page` param instead: the id of the
//! static front page the visitor is reading, which that page carries
//! ([`ferropress_serve::comment_target`]). The comment goes to that page while it is published,
//! whatever the front page setting says by then. An empty `slug` alone stays a 400: the server
//! never guesses which page a visitor at `/` had in front of them.
//!
//! ## Moderation
//!
//! A newly POSTed comment is created with [`CommentStatus::Pending`] — it is NOT
//! publicly visible until a moderator approves it. The list endpoint returns ONLY
//! [`CommentStatus::Approved`] comments, so pending / spam / trashed comments
//! never reach the public island. This mirrors WordPress's default and keeps the
//! unauthenticated POST endpoint from being a direct publish vector.
//!
//! ## Closed comments
//!
//! An author can close comments on one post or page, and the owner on the whole site
//! ([`ferropress_core::comments_open`]: closed site-wide closes every entry, open leaves each
//! entry's own setting). [`create`] then refuses every new comment on a closed entry, replies
//! included, with a 403, whatever the page in front of the visitor shows. Both read the
//! site's setting from the store on every request, never from a cached copy. [`list`] still
//! returns its approved comments, and says whether the entry takes new ones in the
//! [`COMMENTS_OPEN_HEADER`] response header, so the island can show "Comments are closed"
//! instead of the form. The body stays the bare array it always was.
//!
//! ## Threading
//!
//! A comment may carry a `parent` (another comment ON THE SAME entity), and the
//! list DTO exposes that `parent_id` so the island can render a thread. Parent ids
//! for the whole listing are resolved in ONE batched
//! [`get_links_many`](ferropress_core::store::RhypeStore::get_links_many) call
//! (not N+1 traversals).

use std::collections::HashSet;
use std::sync::Arc;

use axum::Json;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode, header};
use serde::{Deserialize, Serialize};

use ferropress_core::comments_open::{site_comments_open, takes_comments};
use ferropress_core::error::CoreError;
use ferropress_core::hook::{HookEvent, HookKind};
use ferropress_core::query::Edge;
use ferropress_core::value::{
    FieldMap, Object, ObjectId, TypeName, Value, datetime_to_rfc3339, now_millis,
};
use ferropress_core::{COMMENT_TYPE, CommentStatus, PAGE_TYPE, POST_TYPE};
use ferropress_serve::datefmt::format_datetime;

use crate::AppState;
use crate::comment_fields;
use crate::fields::{datetime_field, str_field};
use crate::island::{ApiError, ApiJson, ApiQuery, status_is};

/// User-Agent is stored verbatim for moderation; cap it so a hostile client can't
/// store an unbounded header.
const MAX_UA_LEN: usize = 512;
/// Hard cap on APPROVED comments returned for one entity in v1 (pagination is a
/// later increment). The cap is applied AFTER the approved-status filter, to a
/// chronologically-sorted set, keeping the MOST RECENT `MAX_COMMENTS` approved
/// comments — so older non-approved comments can never push approved content out
/// of the window. A reply whose approved parent falls outside the kept window has
/// its `parent_id` dropped (rendered top-level) so the returned thread graph stays
/// closed.
const MAX_COMMENTS: usize = 500;

/// The relation field that lists an entity's comments. Declared
/// `@inverse(Comment.post)` on `Post` and `@inverse(Comment.page)` on `Page`, so
/// the same name traverses either entity's thread via the reverse-edge index.
const COMMENTS_FIELD: &str = "comments";
/// The `Comment.parent` forward relation (threading).
const PARENT_FIELD: &str = "parent";

/// The `GET /api/comments` response header that says whether the entry takes new comments:
/// `true` or `false`.
pub const COMMENTS_OPEN_HEADER: &str = "fp-comments-open";

/// What [`create`] answers, with a 403, for an entry whose comments are closed. The
/// comments island matches this text to tell it from other refusals (`ferropress-islands`
/// `api.rs` mirrors it): change both together.
pub const COMMENTS_CLOSED_MESSAGE: &str = "comments are closed on this page";

/// The hook fired (as a `filter`) just before a new comment is persisted, so an
/// installed moderation plugin can classify it (e.g. set `status: "spam"`).
const COMMENT_CREATE_HOOK: &str = "comment.create";

/// The path key a `slug` param names: the page path decoded once exactly as the page
/// request for it was ([`ferropress_core::decode_request_path`]; raw UTF-8 is accepted too),
/// with its slashes trimmed. `None` for a path no page can be served at (an encoded `/`,
/// bad UTF-8, …): the caller answers that 404, like the page itself.
fn page_key(slug: &str) -> Option<String> {
    ferropress_core::decode_request_path(slug)
        .map(|decoded| ferropress_serve::slug_from_path(&decoded).to_owned())
}

/// The published entry a request names: by `page`, the id of the static front page it was shown
/// at `/` (which wins when both are sent), else by `slug`, its path ([`page_key`]). `NotFound`
/// when no published entry is there.
async fn resolve_target(
    state: &AppState,
    slug: &str,
    page: Option<u64>,
) -> Result<(&'static str, Object), ApiError> {
    let found = match page {
        Some(id) => ferropress_serve::published_page_by_id(&state.store, id)
            .await?
            .map(|page| (PAGE_TYPE, page)),
        None => {
            let key = page_key(slug).ok_or(ApiError::NotFound)?;
            ferropress_serve::resolve_published_entity(&state.store, &key).await?
        }
    };
    found.ok_or(ApiError::NotFound)
}

/// `GET /api/comments?slug=…` (or `?page=…`) query. `slug` is modeled as `Option` so a
/// *missing* param is not an extractor rejection: the handler treats absent and
/// blank identically and returns one uniform 400 JSON error.
#[derive(Deserialize)]
pub struct ListQuery {
    slug: Option<String>,
    /// The static front page's id, sent from `/` in place of `slug` ([`resolve_target`]).
    page: Option<u64>,
}

/// One comment as the public island sees it. `author_email` / `author_ip` /
/// `user_agent` are moderation-only PII and are deliberately NOT exposed.
#[derive(Serialize)]
pub struct CommentDto {
    id: u64,
    author_name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    author_url: Option<String>,
    body: String,
    /// RFC3339 UTC timestamp.
    created_at: String,
    /// The same moment as the site shows dates (its timezone and date format, live), for the
    /// island to print as it is. Empty when the comment has no timestamp.
    date: String,
    /// The comment this one replies to, if any (threading).
    #[serde(skip_serializing_if = "Option::is_none")]
    parent_id: Option<u64>,
}

/// `POST /api/comments` body. The required text fields are `Option` so a missing
/// key becomes a uniform in-handler 400 ("… is required") rather than axum's
/// plain-text 422 deserialize rejection; presence is validated below.
#[derive(Deserialize)]
pub struct CreateBody {
    slug: Option<String>,
    /// The static front page's id, sent from `/` in place of `slug` ([`resolve_target`]).
    page: Option<u64>,
    author_name: Option<String>,
    author_email: Option<String>,
    author_url: Option<String>,
    body: Option<String>,
    /// Optional parent comment id (a reply). Must reference a comment on the same
    /// entity.
    parent_id: Option<u64>,
}

/// `POST /api/comments` response (201). Communicates that the comment is held for
/// moderation rather than published immediately.
#[derive(Serialize)]
pub struct CreateResponse {
    id: u64,
    status: &'static str,
    message: &'static str,
}

/// `GET /api/comments?slug=…` (or `?page=…`) — list the APPROVED comments on the published
/// entity it names, oldest first, each with its `parent_id` for threading, with the
/// [`COMMENTS_OPEN_HEADER`] saying whether it takes new ones.
pub async fn list(
    State(state): State<AppState>,
    ApiQuery(query): ApiQuery<ListQuery>,
) -> Result<([(&'static str, &'static str); 1], Json<Vec<CommentDto>>), ApiError> {
    let (open, comments) = approved_comments(&state, query).await?;
    let open = if open { "true" } else { "false" };
    Ok(([(COMMENTS_OPEN_HEADER, open)], Json(comments)))
}

/// The entry's open/closed state and its approved comments, for [`list`].
async fn approved_comments(
    state: &AppState,
    query: ListQuery,
) -> Result<(bool, Vec<CommentDto>), ApiError> {
    let slug = query.slug.as_deref().unwrap_or("").trim();
    if slug.is_empty() && query.page.is_none() {
        return Err(ApiError::BadRequest("missing or empty `slug`".to_owned()));
    }

    // Only PUBLISHED content has a public comment thread.
    let (entity_type, entity) = resolve_target(state, slug, query.page).await?;
    let open = takes_comments(site_comments_open(state.store.as_ref()).await?, &entity);

    // 1. Gather this entity's comment ids via the inverse-edge traversal.
    let links = state
        .store
        .get_links(&Edge {
            type_name: TypeName::from(entity_type),
            id: entity.id,
            field: COMMENTS_FIELD.to_owned(),
        })
        .await?;
    if links.is_empty() {
        return Ok((open, Vec::new()));
    }
    let comment_ids: Vec<ObjectId> = links.into_iter().map(|(id, _edge)| id).collect();

    // 2. Materialize the comments and keep ONLY the approved ones. The status
    //    filter MUST run before any cap: capping the raw id list first would let a
    //    flood of older spam/pending comments push genuinely-approved (newer)
    //    comments out of the window and silently drop them from public output.
    let comment_type = TypeName::from(COMMENT_TYPE);
    let approved: Vec<_> = state
        .store
        .get_many(&comment_type, &comment_ids)
        .await?
        .into_iter()
        .filter(|obj| status_is(obj, CommentStatus::Approved.as_str()))
        .collect();
    if approved.is_empty() {
        return Ok((open, Vec::new()));
    }

    // 3. Order chronologically and cap to the MOST RECENT `MAX_COMMENTS` approved
    //    comments (drop the oldest overflow — never approved content behind
    //    non-approved rows; real pagination is a later increment). Decorate with
    //    the `created_at` sort key so the comparator reads each field once.
    //    `created_at` is a `DateTime` (epoch-millis), so the i64 sort is exactly
    //    chronological; id is a stable tiebreak. A missing timestamp sorts oldest.
    let mut keyed: Vec<(i64, u64, _)> = approved
        .into_iter()
        .map(|obj| {
            (
                datetime_field(&obj, "created_at").unwrap_or(0),
                obj.id.0,
                obj,
            )
        })
        .collect();
    keyed.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)));
    if keyed.len() > MAX_COMMENTS {
        let overflow = keyed.len() - MAX_COMMENTS;
        keyed.drain(0..overflow);
    }
    let ordered: Vec<_> = keyed.into_iter().map(|(_, _, obj)| obj).collect();

    // 4. Resolve every comment's parent in ONE batched traversal. The groups come
    //    back in the SAME order as `approved_ids`, built from `ordered`'s order, so
    //    the `zip` below stays aligned. `approved_set` lets the DTO mapping drop a
    //    `parent_id` that points outside the returned (approved) set.
    let approved_ids: Vec<ObjectId> = ordered.iter().map(|obj| obj.id).collect();
    let approved_set: HashSet<u64> = approved_ids.iter().map(|ObjectId(n)| *n).collect();
    let parent_groups = state
        .store
        .get_links_many(&comment_type, &approved_ids, PARENT_FIELD)
        .await?;

    // 5. Map to DTOs (a comment has at most one parent — a 1:1 forward relation).
    //    Only surface `parent_id` when the parent is itself in the returned
    //    approved set, so the public thread graph is closed: a reply whose parent
    //    is pending / spam / trashed renders as top-level rather than dangling.
    let settings = state.settings.current();
    let dtos: Vec<CommentDto> = ordered
        .into_iter()
        .zip(parent_groups)
        .map(|(obj, parents)| {
            let parent_id = parents
                .into_iter()
                .next()
                .map(|ObjectId(n)| n)
                .filter(|pid| approved_set.contains(pid));
            let created_at = datetime_field(&obj, "created_at");
            CommentDto {
                id: obj.id.0,
                author_name: str_field(&obj, "author_name").unwrap_or_default(),
                author_url: str_field(&obj, "author_url").filter(|s| !s.is_empty()),
                // Prefer the plain `body`; fall back to the derived `plaintext`.
                body: str_field(&obj, "body")
                    .filter(|s| !s.is_empty())
                    .or_else(|| str_field(&obj, "plaintext"))
                    .unwrap_or_default(),
                // Stored as epoch-millis; the public contract is RFC3339 UTC.
                created_at: created_at.and_then(datetime_to_rfc3339).unwrap_or_default(),
                date: created_at
                    .map(|ms| format_datetime(ms, &settings.date_format, &settings.timezone))
                    .unwrap_or_default(),
                parent_id,
            }
        })
        .collect();

    Ok((open, dtos))
}

/// The JSON payload sent to the `comment.create` filter hook: the proposed
/// comment's moderation-relevant fields, with `status` defaulting to `pending`.
/// A plugin returns the payload with `status` possibly changed; only `status` is
/// read back ([`CommentCreateHookResult`]) — the server-validated body/author
/// stay authoritative, so a filter *classifies* a comment but never rewrites its
/// content.
#[derive(Serialize)]
struct CommentCreateHook<'a> {
    slug: &'a str,
    author_name: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    author_email: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    author_url: Option<&'a str>,
    body: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    parent_id: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    user_agent: Option<&'a str>,
    status: &'a str,
}

/// What the server reads back from the filter's returned payload: the (possibly
/// changed) moderation `status`. Unknown extra fields are ignored; an absent or
/// unrecognized status leaves the comment `pending` — fail-closed, so a malformed
/// plugin response holds the comment for manual review and never auto-publishes.
#[derive(Deserialize)]
struct CommentCreateHookResult {
    #[serde(default)]
    status: Option<CommentStatus>,
}

/// `POST /api/comments` — accept a new comment on the published entity `slug` or `page`
/// names. Created [`CommentStatus::Pending`] by default (held for moderation) so
/// it does not appear in [`list`] until approved; the `comment.create` filter hook
/// may reclassify it first (e.g. a spam plugin sets [`CommentStatus::Spam`]).
pub async fn create(
    State(state): State<AppState>,
    headers: HeaderMap,
    ApiJson(body): ApiJson<CreateBody>,
) -> Result<(StatusCode, Json<CreateResponse>), ApiError> {
    // --- validate inputs (messages are author-written and client-safe) ---
    let slug = body.slug.as_deref().unwrap_or("").trim();
    if slug.is_empty() && body.page.is_none() {
        return Err(ApiError::BadRequest("`slug` is required".to_owned()));
    }

    // The field rules are shared with the admin's comment create (`comment_fields`).
    let author_name = comment_fields::author_name(body.author_name.as_deref().unwrap_or(""))
        .map_err(ApiError::BadRequest)?;
    let comment_body =
        comment_fields::body(body.body.as_deref().unwrap_or("")).map_err(ApiError::BadRequest)?;
    let author_email = comment_fields::author_email(body.author_email.as_deref())
        .map_err(ApiError::BadRequest)?
        .map(str::to_owned);
    let author_url = comment_fields::author_url(body.author_url.as_deref())
        .map_err(ApiError::BadRequest)?
        .map(str::to_owned);

    // --- resolve the target (published Post / Page) ---
    let (entity_type, entity) = resolve_target(&state, slug, body.page).await?;
    // The entry's own path, which is what the moderation hook gets however it was named.
    let path_field = if entity_type == PAGE_TYPE {
        "path"
    } else {
        "slug"
    };
    let entry_path = str_field(&entity, path_field).unwrap_or_default();

    // A closed entry, or any entry on a site closed to comments, takes no new comment, a reply
    // included, whatever page the visitor has.
    if !takes_comments(site_comments_open(state.store.as_ref()).await?, &entity) {
        return Err(ApiError::Forbidden(COMMENTS_CLOSED_MESSAGE.to_owned()));
    }

    // A reply holds the moderation lock from the parent check until it is linked, so
    // an admin permanently deleting the parent (which re-parents the replies it finds,
    // then cascades) can't run in between and take this reply down with it.
    let _reply_guard = match body.parent_id {
        Some(_) => Some(state.comment_lock.lock().await),
        None => None,
    };

    // --- if it is a reply, the parent must be an existing comment on THIS entity ---
    if let Some(parent_id) = body.parent_id {
        let siblings = state
            .store
            .get_links(&Edge {
                type_name: TypeName::from(entity_type),
                id: entity.id,
                field: COMMENTS_FIELD.to_owned(),
            })
            .await?;
        let belongs = siblings.iter().any(|(ObjectId(id), _)| *id == parent_id);
        if !belongs {
            return Err(ApiError::BadRequest(
                "`parent_id` does not reference a comment on this content".to_owned(),
            ));
        }
    }

    // --- build the comment (PENDING moderation) ---
    // Timestamp is stored as epoch-millis (`Value::DateTime`); the API formats it
    // back to RFC3339 on read.
    let created_at_ms = now_millis();
    let user_agent = headers
        .get(header::USER_AGENT)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.chars().take(MAX_UA_LEN).collect::<String>())
        .filter(|s| !s.is_empty());

    // --- comment.create moderation FILTER hook ---
    // Default moderation state is `pending`. An installed plugin may reclassify
    // the comment (e.g. mark it spam) before it is persisted. The hook is skipped
    // entirely when nothing is registered, so the common no-plugin path keeps zero
    // overhead and no thread hop.
    let mut status = CommentStatus::Pending;
    if state.hooks.has_hooks(COMMENT_CREATE_HOOK) {
        let payload = serde_json::to_value(CommentCreateHook {
            slug: &entry_path,
            author_name,
            author_email: author_email.as_deref(),
            author_url: author_url.as_deref(),
            body: comment_body,
            parent_id: body.parent_id,
            user_agent: user_agent.as_deref(),
            status: status.as_str(),
        })
        .map_err(|e| {
            ApiError::Internal(CoreError::Store(format!("serializing hook payload: {e}")))
        })?;
        let event = HookEvent {
            name: COMMENT_CREATE_HOOK.to_owned(),
            kind: HookKind::Filter,
            payload,
        };
        // extism calls are synchronous + CPU-bound; run dispatch off the async
        // runtime. The dispatcher is `Arc`-shared and `Send + Sync`.
        let hooks = Arc::clone(&state.hooks);
        let filtered = tokio::task::spawn_blocking(move || hooks.dispatch(event))
            .await
            .map_err(|e| {
                ApiError::Internal(CoreError::Store(format!("hook dispatch task failed: {e}")))
            })?
            .map_err(ApiError::Internal)?;
        if let Ok(CommentCreateHookResult {
            status: Some(decided),
        }) = serde_json::from_value::<CommentCreateHookResult>(filtered.payload)
        {
            status = decided;
        }
    }

    let mut fields: FieldMap = FieldMap::new();
    fields.insert(
        "status".to_owned(),
        Value::String(status.as_str().to_owned()),
    );
    // The island form is plain text: store it as `body` and mirror it into the
    // `@vectorize` source `plaintext` so moderation search sees it.
    fields.insert("body".to_owned(), Value::String(comment_body.to_owned()));
    fields.insert(
        "plaintext".to_owned(),
        Value::String(comment_body.to_owned()),
    );
    fields.insert(
        "author_name".to_owned(),
        Value::String(author_name.to_owned()),
    );
    if let Some(email) = author_email {
        fields.insert("author_email".to_owned(), Value::String(email));
    }
    if let Some(url) = author_url {
        fields.insert("author_url".to_owned(), Value::String(url));
    }
    if let Some(ua) = user_agent {
        fields.insert("user_agent".to_owned(), Value::String(ua));
    }
    fields.insert("created_at".to_owned(), Value::DateTime(created_at_ms));

    // Inline relation: the comment attaches to EXACTLY ONE of post/page (the
    // resolved type), enforcing the schema's app-level mutual exclusion. Relation
    // values are the target id as an integer (the engine stages the forward +
    // reverse edges in the same txn as the object).
    let relation_field = match entity_type {
        POST_TYPE => "post",
        PAGE_TYPE => "page",
        // `resolve_published_entity` only ever returns POST_TYPE / PAGE_TYPE.
        other => {
            return Err(ApiError::Internal(CoreError::Store(format!(
                "unexpected entity type {other} from slug resolution"
            ))));
        }
    };
    fields.insert(relation_field.to_owned(), Value::U64(entity.id.0));
    if let Some(parent_id) = body.parent_id {
        fields.insert(PARENT_FIELD.to_owned(), Value::U64(parent_id));
    }

    let id = state
        .store
        .create(&TypeName::from(COMMENT_TYPE), fields)
        .await?;

    // The public response must NOT disclose a spam/trash classification — telling a
    // spammer their comment was flagged lets them tune around the filter — so any
    // non-approved outcome reports uniformly as `pending` / "awaiting moderation".
    // (A filter that auto-approves a trusted commenter is reflected honestly.)
    let (resp_status, message) = match status {
        CommentStatus::Approved => (CommentStatus::Approved.as_str(), "comment posted"),
        _ => (
            CommentStatus::Pending.as_str(),
            "comment received and awaiting moderation",
        ),
    };

    Ok((
        StatusCode::CREATED,
        Json(CreateResponse {
            id: id.0,
            status: resp_status,
            message,
        }),
    ))
}
