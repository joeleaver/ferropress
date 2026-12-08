//! Taxonomies + terms.

use serde::{Deserialize, Serialize};
use web_sys::RequestCredentials;

use gloo_net::http::Request;

use super::encode_query;
use super::{ApiError, NETWORK_ERROR, classify};

// ── taxonomies + terms ──────────────────────────────────────────────────────────
//
// Mirrors `ferropress-http::admin::terms`. Reads (`list_taxonomies`, `list_terms`)
// are any editing role; writes (`create_term`/`update_term`/`delete_term`) are
// Editor+ (`ManageTerms`) — the post editor's own inline TAG creation does not go
// through these (it rides `SaveRequest::new_terms`/`CreateRequest::new_terms`
// instead, gated by the post-edit permission, never `ManageTerms`).

/// One taxonomy, for the assignment panels + the term-management screen. Mirrors
/// `ferropress-http::admin::terms::TaxonomyDto`. (`Default` only to satisfy the
/// rinch `#[component]` macro — `TaxonomyPanel` takes it as a prop.)
#[derive(Clone, PartialEq, Default, Deserialize, Debug)]
pub struct TaxonomyDto {
    pub id: u64,
    /// Stable key (`"category"`, `"tag"`) — the archive URL base + the API handle.
    #[serde(default)]
    pub key: String,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub hierarchical: bool,
    #[serde(default)]
    pub multiple: bool,
}

/// One term row, flat-with-depth (the client renders the hierarchy by indenting
/// `depth`, the pages/menus idiom). Mirrors `ferropress-http::admin::terms::TermDto`.
#[derive(Clone, PartialEq, Deserialize)]
pub struct TermDto {
    pub id: u64,
    #[serde(default)]
    pub slug: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub description: String,
    /// The parent term's id (`None` = a root term).
    #[serde(default)]
    pub parent: Option<u64>,
    /// Depth in the tree (root = 0) — the indent the checklist/list renders.
    #[serde(default)]
    pub depth: usize,
    /// DIRECT published-post assignments (see the server doc comment for why this
    /// is never "posts affected by deleting this term").
    #[serde(default)]
    pub count: usize,
    /// `meta._rev` (SF12) — the Terms screen's edit form snapshots this on load and echoes
    /// it back as [`update_term`]'s `expected_rev` on save.
    #[serde(default)]
    pub rev: i64,
}

/// `GET /admin/api/terms` response: the taxonomy's terms plus a truncation flag
/// (mirrors [`LinkCandidates::posts_truncated`]).
#[derive(Clone, Deserialize)]
pub struct ListTermsResponse {
    #[serde(default)]
    pub terms: Vec<TermDto>,
    /// Only ever `true` for a `limit`-bounded call (`list_terms`'s own doc
    /// comment — an unbounded call always returns the whole vocabulary,
    /// never partial). The ONE bounded caller today, the tag token-input's
    /// suggestion combobox (`load_suggestions`), does not yet surface this —
    /// a search matching more than its 8-item cap silently shows only the
    /// first 8 with no "keep typing to narrow" affordance (unlike the
    /// link-candidate picker's `posts_truncated`, which IS surfaced). A real,
    /// tracked UX gap, left for Inc-3's adversarial review (the S2 tag-input
    /// combobox owns the keyboard-nav state this would need to thread
    /// through, and reworking that is out of S3's scope) rather than papered
    /// over by dropping the field the server correctly sends.
    #[serde(default)]
    #[allow(dead_code)]
    pub truncated: bool,
}

/// The created/updated term echoed back to the client. Mirrors
/// `ferropress-http::admin::terms::TermRef`.
#[derive(Clone, PartialEq, Deserialize)]
pub struct TermRef {
    pub id: u64,
    #[serde(default)]
    pub slug: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub parent: Option<u64>,
    /// `meta._rev` AFTER this write (SF12) — refresh the client's local snapshot
    /// with this rather than re-fetching, so an immediate second edit still carries
    /// a live precondition.
    #[serde(default)]
    pub rev: i64,
}

#[derive(Serialize)]
struct CreateTermBody<'a> {
    taxonomy: &'a str,
    name: &'a str,
    slug: Option<&'a str>,
    description: &'a str,
    parent: Option<u64>,
}

#[derive(Serialize)]
struct UpdateTermBody<'a> {
    name: &'a str,
    slug: Option<&'a str>,
    description: &'a str,
    parent: Option<u64>,
    /// SF12 optimistic-concurrency precondition — see [`TermDto::rev`].
    expected_rev: Option<i64>,
}

/// `GET /admin/api/taxonomies` — every taxonomy, key-sorted. Any editing role.
pub async fn list_taxonomies() -> Result<Vec<TaxonomyDto>, ApiError> {
    let resp = Request::get("/admin/api/taxonomies")
        .credentials(RequestCredentials::SameOrigin)
        .send()
        .await
        .map_err(|_| ApiError::Message(NETWORK_ERROR.to_owned()))?;
    if !resp.ok() {
        return Err(classify(resp).await);
    }
    resp.json::<Vec<TaxonomyDto>>()
        .await
        .map_err(|e| ApiError::Message(e.to_string()))
}

/// `GET /admin/api/terms?taxonomy={key}` — a taxonomy's terms, flat-with-depth.
/// `counts: false` funds the post editor's cheap `?counts=0` mode (the management
/// screen, which shows the count column, passes `true`); `q`/`limit` fund bounded
/// suggestions — `q: None, limit: None` returns the whole vocabulary, unbounded.
pub async fn list_terms(
    taxonomy: &str,
    counts: bool,
    q: Option<&str>,
    limit: Option<usize>,
) -> Result<ListTermsResponse, ApiError> {
    let mut url = format!("/admin/api/terms?taxonomy={}", encode_query(taxonomy));
    if !counts {
        url.push_str("&counts=0");
    }
    if let Some(needle) = q.map(str::trim).filter(|s| !s.is_empty()) {
        url.push_str(&format!("&q={}", encode_query(needle)));
    }
    if let Some(limit) = limit {
        url.push_str(&format!("&limit={limit}"));
    }
    let resp = Request::get(&url)
        .credentials(RequestCredentials::SameOrigin)
        .send()
        .await
        .map_err(|_| ApiError::Message(NETWORK_ERROR.to_owned()))?;
    if !resp.ok() {
        return Err(classify(resp).await);
    }
    resp.json::<ListTermsResponse>()
        .await
        .map_err(|e| ApiError::Message(e.to_string()))
}

/// `POST /admin/api/terms` — create a term (`ManageTerms`). `slug: None` derives one
/// from `name`. On failure the server's `{ error }` message (400 empty name/bad
/// parent/cycle/depth, 409 sibling-slug or archive-path clash) is surfaced verbatim;
/// a 401 routes back to login.
pub async fn create_term(
    taxonomy: &str,
    name: &str,
    slug: Option<&str>,
    description: &str,
    parent: Option<u64>,
) -> Result<TermRef, ApiError> {
    let built = Request::post("/admin/api/terms")
        .credentials(RequestCredentials::SameOrigin)
        .json(&CreateTermBody {
            taxonomy,
            name,
            slug,
            description,
            parent,
        });
    let req = built.map_err(|e| ApiError::Message(e.to_string()))?;
    let resp = req
        .send()
        .await
        .map_err(|_| ApiError::Message(NETWORK_ERROR.to_owned()))?;
    if !resp.ok() {
        return Err(classify(resp).await);
    }
    resp.json::<TermRef>()
        .await
        .map_err(|e| ApiError::Message(e.to_string()))
}

/// `PUT /admin/api/terms/{id}` — update a term to the full desired state
/// (`ManageTerms`). `expected_rev` is the SF12 lost-update guard: `Some` and stale →
/// the server 409s the whole write rather than silently reverting a rename/re-parent
/// that happened elsewhere; `None` skips the check. On failure the server's message
/// (400/409, including the 409 the stale-rev guard produces) is surfaced verbatim; a
/// 401 routes back to login.
pub async fn update_term(
    id: u64,
    name: &str,
    slug: Option<&str>,
    description: &str,
    parent: Option<u64>,
    expected_rev: Option<i64>,
) -> Result<TermRef, ApiError> {
    let built = Request::put(&format!("/admin/api/terms/{id}"))
        .credentials(RequestCredentials::SameOrigin)
        .json(&UpdateTermBody {
            name,
            slug,
            description,
            parent,
            expected_rev,
        });
    let req = built.map_err(|e| ApiError::Message(e.to_string()))?;
    let resp = req
        .send()
        .await
        .map_err(|_| ApiError::Message(NETWORK_ERROR.to_owned()))?;
    if !resp.ok() {
        return Err(classify(resp).await);
    }
    resp.json::<TermRef>()
        .await
        .map_err(|e| ApiError::Message(e.to_string()))
}

/// `DELETE /admin/api/terms/{id}` — delete a term (`ManageTerms`); children are
/// re-homed to its parent. The success response is `204 No Content` — this must NOT
/// attempt to parse a JSON body (SF13). On failure the server's `{ error }` message
/// (409 naming the re-home slug collision) is surfaced verbatim; a 401 routes back
/// to login.
pub async fn delete_term(id: u64) -> Result<(), ApiError> {
    let resp = Request::delete(&format!("/admin/api/terms/{id}"))
        .credentials(RequestCredentials::SameOrigin)
        .send()
        .await
        .map_err(|_| ApiError::Message(NETWORK_ERROR.to_owned()))?;
    if !resp.ok() {
        return Err(classify(resp).await);
    }
    Ok(())
}
