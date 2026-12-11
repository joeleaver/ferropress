//! The Terms API's wire shapes: what the service returns and what a caller sends. The
//! request types are plain `serde` data (no transport types), so the HTTP handlers and
//! any other admin surface (MCP) deserialize the same shapes and hand them to
//! [`super::service`].

use serde::{Deserialize, Serialize};

/// One taxonomy, for the admin's vocabulary pickers + the term-management screen.
#[derive(Serialize)]
pub struct TaxonomyDto {
    pub id: u64,
    /// Stable key (`"category"`, `"tag"`) — the archive URL base + the API handle.
    pub key: String,
    pub label: String,
    pub hierarchical: bool,
    pub multiple: bool,
}

/// One term row in the management list: flat-with-depth (the admin renders the
/// hierarchy by indenting `depth`, the menus/pages idiom), siblings name-sorted.
#[derive(Clone, Serialize)]
pub struct TermDto {
    pub id: u64,
    pub slug: String,
    pub name: String,
    pub description: String,
    /// The parent term's id (`None` = a root term).
    pub parent: Option<u64>,
    /// Depth in the tree (root = 0) — the indent the list renders.
    pub depth: usize,
    /// DIRECT assignments: how many PUBLISHED posts hold exactly this term (WP's
    /// admin count column semantics — the archive's rolled-up total is a different,
    /// serve-side number). Derived live, never the dead stored `count` column.
    pub count: usize,
    /// `meta._rev` (SF12) — a TermEditor form opened from this row should snapshot
    /// this and echo it back as [`UpdateTermRequest::expected_rev`] on save.
    pub rev: i64,
}

/// One term on its own, resolved from just its id (what [`super::service::get`]
/// returns): the [`TermDto`] fields plus what a list row gets from its context —
/// the owning taxonomy's key and the term's public archive URL.
#[derive(Serialize)]
pub struct TermDetail {
    pub id: u64,
    /// The owning taxonomy's KEY (`"category"`, `"tag"`).
    pub taxonomy: String,
    pub slug: String,
    pub name: String,
    pub description: String,
    pub parent: Option<u64>,
    /// Depth in the tree (root = 0).
    pub depth: usize,
    /// DIRECT published-post assignments (the same number as [`TermDto::count`]).
    pub count: usize,
    /// The site-relative archive URL, `/{taxonomy}/{ancestor slugs…}/{slug}`.
    pub url: String,
    /// `meta._rev`, the optimistic-concurrency token (see [`TermDto::rev`]).
    pub rev: i64,
}

/// `GET /admin/api/terms` response: the taxonomy's terms (name-asc/DFS-ordered, capped
/// at `limit`) plus a truncation flag — mirrors `LinkCandidatesResponse::posts_truncated`
/// — so the UI can prompt a narrower `q` once volume passes the limit.
#[derive(Serialize)]
pub struct ListTermsResponse {
    pub terms: Vec<TermDto>,
    pub truncated: bool,
}

/// The created/updated term echoed back to the client.
#[derive(Serialize)]
pub struct TermRef {
    pub id: u64,
    pub slug: String,
    pub name: String,
    pub parent: Option<u64>,
    /// `meta._rev` AFTER this write (SF12) — lets the client refresh its local
    /// snapshot without a re-fetch, so an immediate second edit still carries a
    /// live precondition.
    pub rev: i64,
}

/// `GET /admin/api/terms` query: which taxonomy's terms to list, plus the CHEAP-mode
/// knobs the post editor's assignment panels need (they show name/slug/hierarchy only,
/// never the live count).
#[derive(Deserialize)]
pub struct ListTermsQuery {
    /// The taxonomy KEY (`"category"`, `"tag"`).
    pub taxonomy: String,
    /// `0` skips the live-count derivation entirely (see [`super::service::list`]'s doc) —
    /// `Option<u8>`, not `bool`: a plain query string (`serde_urlencoded`) parses a
    /// Rust `bool` field only from the literal strings `"true"`/`"false"`, not `"0"`/
    /// `"1"`, so a bool field would silently reject `?counts=0` as a 400 rather than
    /// take the fast path. Absent, or any non-zero value, keeps counts (today's
    /// behavior, and the term-management screen's own default).
    #[serde(default)]
    pub counts: Option<u8>,
    /// A part of the name OR slug, ignoring case and Latin accents
    /// (`ferropress_core::term_search_key`), plus the term whose stored slug is this
    /// text's slug (the one a new inline tag of this name reuses) — funds bounded tag
    /// suggestions (design ruling Q5/Q8) without dumping the whole vocabulary. See
    /// [`super::service::list`].
    #[serde(default)]
    pub q: Option<String>,
    /// Caps the returned (already name-asc/DFS-ordered) rows; see [`super::service::TERM_LIST_MAX_LIMIT`].
    #[serde(default)]
    pub limit: Option<usize>,
}

/// `POST /admin/api/terms` body.
#[derive(Deserialize)]
pub struct CreateTermRequest {
    /// The taxonomy KEY the term belongs to.
    pub taxonomy: String,
    pub name: String,
    /// Explicit slug; when absent/empty one is derived from the name.
    #[serde(default)]
    pub slug: Option<String>,
    #[serde(default)]
    pub description: String,
    /// Parent term id (hierarchical taxonomies only).
    #[serde(default)]
    pub parent: Option<u64>,
}

/// `PUT /admin/api/terms/{id}` body — the FULL desired state (a WP term-edit form):
/// `slug: None` keeps the current slug; `parent: None` means "a root term" (so
/// clearing a parent is expressible); `description` is the full desired text.
#[derive(Deserialize)]
pub struct UpdateTermRequest {
    pub name: String,
    #[serde(default)]
    pub slug: Option<String>,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub parent: Option<u64>,
    /// The `rev` (SF12) the client's form was loaded/last-saved at. `Some` and
    /// stale (≠ the term's CURRENT `meta._rev`, checked atomically under
    /// `taxonomy_lock`) → 409, the whole write refused, so a stale form can never
    /// silently revert a rename or re-parent that happened elsewhere. `None` skips
    /// the check entirely (an older/other client that doesn't send it keeps
    /// today's last-write-wins behavior) — never a hazard the SERVER introduces,
    /// only one an opted-in client closes.
    #[serde(default)]
    pub expected_rev: Option<i64>,
}
