//! Taxonomy + Term admin surface — the WP "Categories / Tags" management backend
//! (taxonomy slice, gap #3), plus the shared term-creation core the post editor's
//! inline tag creation rides (see [`posts`](super::posts)).
//!
//! The handlers here only parse the request and shape the response; every operation,
//! rule, capability check and lock lives in [`service`], the layer any other admin
//! surface (MCP) calls too, with the caller's [`AuthedUser`].
//!
//! ## Auth split (WP-faithful)
//! * READ endpoints ([`fn@list_taxonomies`], [`fn@list`]) gate on `EditOwnContent`
//!   (Contributor+): anyone who can edit content needs the vocabulary to pick from.
//! * Term WRITE endpoints ([`fn@create`], [`fn@update`], [`fn@delete`]) gate on `ManageTerms`
//!   (Editor+, WP's `manage_categories`).
//! * The ONE sub-Editor creation route is the post save's inline tag creation
//!   (`check_new_term` + `insert_new_term` via `posts::save`/`create`): tags-only (a
//!   NON-hierarchical taxonomy), gated by the post-edit gate, never by `ManageTerms`.
//! * Taxonomy rows themselves have NO create/delete endpoint in v1 — they are
//!   provisioned by the `ferropress-schema` migrate tool (deleting one cascades to
//!   every term in it and strips them from every post; that footgun stays unexposed).
//!
//! ## Integrity rules
//! * **Per-sibling slug uniqueness** (WP model): a term's slug is unique among the
//!   terms sharing its (taxonomy, parent). `Term.slug` is `@indexed`, NOT `@unique` —
//!   the engine enforces nothing — so every mutation runs an in-memory check over the
//!   taxonomy's term set UNDER [`AppState::taxonomy_lock`] (pre-check + write must be
//!   atomic or two concurrent creates both pass).
//! * **Sibling names** (WP model): a create refuses a second term of a sibling's name
//!   unless it is given a slug of its own (`wp_insert_term`); an update may rename or
//!   re-parent a term onto a sibling's name, since it keeps or is given its own slug
//!   (`wp_update_term`). Only the slug must be unique; an inline tag of a name two
//!   siblings share reuses the same one every time (`ferropress_core::reusable_term`).
//! * **Hierarchy**: `parent` only in a `hierarchical` taxonomy, same-taxonomy only,
//!   cycle-free, and the whole chain (plus the moved subtree) stays ≤
//!   `MAX_TERM_DEPTH`. Guards run on an in-memory snapshot of the taxonomy's terms
//!   (`tree` — the menus whole-forest-validation discipline), never piecemeal store
//!   walks.
//! * **Archive-path collision guard**: a term's computed public archive path
//!   (`{taxonomy_key}/{ancestor slugs…}/{slug}`) must not equal an existing Post slug
//!   or Page path (any status — a draft that later publishes would collide), or the
//!   term archive would silently shadow live content. Checked for every path that
//!   MOVES: on create, on a rename/re-parent (the term + every descendant), and on a
//!   delete (the re-homed children + their subtrees). An UNCHANGED path is never
//!   re-checked — a later-arising occupant must not brick name-only edits. The guard
//!   is BIDIRECTIONAL: the page handlers run the reverse check
//!   (`all_term_archive_paths`) while holding `taxonomy_lock`, so neither creation
//!   order can land a page and a term archive on one path.
//! * **Reserved slugs**: `page` (the pagination path token — `/…/page/2` must never
//!   be parseable as a term) and `feed` (future per-archive feeds) are forbidden term
//!   slugs at every level.
//! * **Eventless-link touch**: `link`/`unlink` put NO ChangeEvent on the store feed, and a
//!   term's `taxonomy`/`parent` are links. A Term CREATE event would reach the (Inc-2)
//!   live `TaxonomyHandle` BEFORE its taxonomy link commits — leaving the handle
//!   permanently stale — so every mutation ends with a `meta._rev` bump (`rev`:
//!   `touch_term` for create/delete-settle; `update`'s own scalar write inlines the
//!   identical bump via `bumped_meta`, since it IS already the settling write and a
//!   second store round-trip would be wasted) — one settling `Term` Update AFTER all
//!   link work, the `touch_menu` idiom. `_rev` doubles (SF12) as [`TermDto`]/
//!   [`TermRef`]'s optimistic-concurrency token: [`UpdateTermRequest::expected_rev`]
//!   refuses a stale TermEditor form's save rather than silently reverting a
//!   rename/re-parent that happened elsewhere.
//!
//! ## Lock order
//!
//! Three locks guard the content path namespace, and every code path that takes more
//! than one takes them in ONE order: **`hierarchy_lock` → `redirect_lock` →
//! `taxonomy_lock`** (see [`AppState::taxonomy_lock`]).
//!
//! * This module's operations ([`service`]) take `taxonomy_lock`; a create, an update or
//!   a delete (which re-homes children), each putting archives at new URLs it checks for
//!   manual redirects and site files, take `redirect_lock` first. None takes
//!   `hierarchy_lock`, so they can't close a cycle.
//! * Page create/save take all three, in that order, and call
//!   `all_term_archive_paths` with `taxonomy_lock` held.
//! * A post create, and a post save that moves its slug or creates inline tags, take
//!   `redirect_lock`, then assign terms (the inline tag creation through
//!   `check_new_term` + `insert_new_term`), which takes `taxonomy_lock` inside it.
//!
//! `check_new_term` and `insert_new_term` do NOT lock: their caller holds
//! `redirect_lock` and `taxonomy_lock` already, from the check through the write.
//!
//! Deriveds: `Term.plaintext` (the `@vectorize` source) is `name + description`,
//! refreshed on every write. The stored `Term.count` column is intentionally DEAD —
//! never written, never read; counts are DERIVED live (published-filtered) so they
//! can't drift (the change feed can't reliably maintain a stored count: membership
//! edits are eventless links).

mod fields;
mod model;
mod rev;
pub mod service;
mod tree;

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;

use super::{AdminError, AdminJson, AuthedUser};
use crate::AppState;

pub use model::{
    CreateTermRequest, ListTermsQuery, ListTermsResponse, TaxonomyDto, TermDetail, TermDto,
    TermRef, UpdateTermRequest,
};

// The pieces other admin modules share: the post save's inline tag creation and
// term-plan validation (and its manual-redirect pre-check), the page handlers' reverse archive-path guard, and the menu
// link-candidate picker's term ordering.
pub(super) use fields::{resolve_term_slug, single_link};
pub(super) use service::{CheckedTerm, check_new_term, ensure_archive_urls_free, insert_new_term};
pub(super) use tree::{
    TermRow, all_term_archive_paths, flatten_tree, load_term_rows, taxonomy_by_key,
};

/// `GET /admin/api/taxonomies` — every taxonomy, key-sorted. See [`service::list_taxonomies`].
pub async fn list_taxonomies(
    State(state): State<AppState>,
    who: AuthedUser,
) -> Result<Json<Vec<TaxonomyDto>>, AdminError> {
    Ok(Json(service::list_taxonomies(&state, &who).await?))
}

/// `GET /admin/api/terms?taxonomy={key}` — the taxonomy's terms as a flat-with-depth
/// tree. See [`service::list`] for the `counts`/`q`/`limit` contract.
pub async fn list(
    State(state): State<AppState>,
    who: AuthedUser,
    Query(query): Query<ListTermsQuery>,
) -> Result<Json<ListTermsResponse>, AdminError> {
    Ok(Json(service::list(&state, &who, &query).await?))
}

/// `POST /admin/api/terms` — create a term (`ManageTerms`, Editor+).
pub async fn create(
    State(state): State<AppState>,
    who: AuthedUser,
    AdminJson(body): AdminJson<CreateTermRequest>,
) -> Result<Json<TermRef>, AdminError> {
    Ok(Json(service::create(&state, &who, &body).await?))
}

/// `PUT /admin/api/terms/{id}` — update a term to the full desired state
/// (`ManageTerms`). See [`service::update`].
pub async fn update(
    State(state): State<AppState>,
    who: AuthedUser,
    Path(id): Path<u64>,
    AdminJson(body): AdminJson<UpdateTermRequest>,
) -> Result<Json<TermRef>, AdminError> {
    Ok(Json(service::update(&state, &who, id, &body).await?))
}

/// `DELETE /admin/api/terms/{id}` — delete a term (`ManageTerms`), 204. See
/// [`service::delete`] for how its children are re-homed.
pub async fn delete(
    State(state): State<AppState>,
    who: AuthedUser,
    Path(id): Path<u64>,
) -> Result<StatusCode, AdminError> {
    service::delete(&state, &who, id).await?;
    Ok(StatusCode::NO_CONTENT)
}
