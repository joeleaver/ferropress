//! The Terms service: every operation, rule, capability check and lock behind the
//! admin Terms API, callable by any admin surface (the HTTP handlers in [`super`]
//! today, MCP next) with the caller's [`AuthedUser`]. No transport types: inputs are
//! the plain request shapes re-exported from [`super`] ([`super::CreateTermRequest`] …), outputs the response DTOs, errors
//! [`AdminError`] (each variant maps to the HTTP status the handlers return).
//!
//! * Reads ([`fn@list_taxonomies`], [`fn@list`], [`fn@get`]) require `EditOwnContent` and take no lock.
//! * Writes ([`fn@create`], [`fn@update`], [`fn@delete`]) require `ManageTerms` and run under
//!   [`AppState::taxonomy_lock`]; [`fn@update`], which can move archive URLs and so records
//!   redirects, takes [`AppState::redirect_lock`] before it (see the lock-order section of
//!   [`super`]).
//! * `create_term_core` is the single term-creation path, shared with the post save's
//!   inline tag creation; its caller holds `taxonomy_lock`.

mod create;
mod delete;
mod get;
mod moves;
mod update;

use std::collections::{HashMap, HashSet};

use ferropress_core::role::Capability;
use ferropress_core::value::{ObjectId, TypeName};
use ferropress_core::{POST_TYPE, TAXONOMY_TYPE, TERM_TYPE};

use super::fields::{bool_field, is_published};
use super::model::{ListTermsQuery, ListTermsResponse, TaxonomyDto, TermDto};
use super::tree::{flatten_tree, load_term_rows, taxonomy_by_key};
use crate::AppState;
use crate::admin::{AdminError, AuthedUser};
use crate::fields::str_field;

pub use create::create;
pub(in crate::admin) use create::create_term_core;
pub use delete::delete;
pub use get::get;
pub use update::update;

/// The hard ceiling on an explicit `limit` (a runaway-payload guard), mirrors
/// the menus link-candidate picker's `LINK_CANDIDATE_MAX_LIMIT`. Unlike that endpoint, an ABSENT `limit`
/// here is unbounded by design (see [`list`]'s doc comment) — there is no matching
/// "default" constant.
pub const TERM_LIST_MAX_LIMIT: usize = 200;

/// Every taxonomy (`GET /admin/api/taxonomies`), key-sorted. Readable by anyone who
/// can edit content (the editor's assignment panel needs the vocabulary).
pub async fn list_taxonomies(
    state: &AppState,
    who: &AuthedUser,
) -> Result<Vec<TaxonomyDto>, AdminError> {
    who.require(Capability::EditOwnContent)?;

    let mut out: Vec<TaxonomyDto> = state
        .store
        .scan(&TypeName::from(TAXONOMY_TYPE))
        .await?
        .iter()
        .map(|o| TaxonomyDto {
            id: o.id.0,
            key: str_field(o, "key").unwrap_or_default(),
            label: str_field(o, "label").unwrap_or_default(),
            hierarchical: bool_field(o, "hierarchical"),
            multiple: bool_field(o, "multiple"),
        })
        .collect();
    out.sort_by(|a, b| a.key.cmp(&b.key).then(a.id.cmp(&b.id)));
    Ok(out)
}

/// The taxonomy's terms (`GET /admin/api/terms?taxonomy={key}`) as a flat-with-depth
/// tree (DFS, siblings case-folded-name-asc — Term has no ordinal column, so the
/// order is pinned here and mirrored by the serve-side TaxonomyHandle), each with its
/// live DIRECT published-post count. Readable by anyone who can edit content.
///
/// `?counts=0` skips the count derivation ENTIRELY — no `get_links_many`, no `get_many`
/// — for the post editor's assignment panels, which never display it (unlike the Terms
/// management screen, which does and so omits the query param, defaulting to counted).
/// `q` (name-or-slug substring) + an EXPLICIT `limit` (capped at
/// [`TERM_LIST_MAX_LIMIT`] when given; ABSENT `limit` returns the whole matching set,
/// unbounded — see below) fund bounded tag suggestions without ever dumping the whole
/// vocabulary (design ruling Q5/Q8); `truncated` mirrors the link-candidates picker's
/// `posts_truncated` so the UI can prompt a narrower search. `q`/`limit` target the
/// FLAT (non-hierarchical) case — a matching row's ANCESTORS are not specially kept
/// visible, so filtering a hierarchical taxonomy can orphan a matched child under an
/// absent parent row. The pinned client design never sends `q` for the category
/// checklist (it always shows the full small vocabulary); a future hierarchical search
/// UI needs the ruling's separate "keep ancestors visible" treatment, client-side, on
/// top of this.
///
/// Unlike the link-candidates picker (Posts are potentially unbounded, so a missing
/// `limit` there still defaults to a bounded page), an ABSENT `limit` HERE returns
/// everything — unchanged from this endpoint's pre-existing (pre-B2(c)) behavior. The
/// Terms management screen and the category checklist both rely on that: a silent
/// default cap would quietly hide real categories/tags past it. `limit` only bounds
/// when a caller opts in (the tag-suggestion path).
pub async fn list(
    state: &AppState,
    who: &AuthedUser,
    query: &ListTermsQuery,
) -> Result<ListTermsResponse, AdminError> {
    who.require(Capability::EditOwnContent)?;

    let taxonomy = taxonomy_by_key(state, &query.taxonomy).await?;
    let rows = load_term_rows(state, taxonomy.id).await?;
    let want_counts = query.counts != Some(0);

    // Skipped ENTIRELY (no store read at all) when the caller doesn't want counts —
    // this is the near-full published-post scan `?counts=0` exists to avoid.
    let counts: HashMap<u64, usize> = if want_counts {
        let ids: Vec<ObjectId> = rows.keys().map(|id| ObjectId(*id)).collect();
        published_direct_counts(state, &ids).await?
    } else {
        HashMap::new()
    };

    let needle = query
        .q
        .as_deref()
        .map(|s| s.trim().to_lowercase())
        .filter(|s| !s.is_empty());
    // SF2 "slug-truth": also compare the query's OWN slugified form against
    // the stored slug, so a case/space variant of an existing term's name
    // ("Sea Glass" typed against the stored "sea-glass") still resolves as
    // the SAME term — a plain lowercased substring check alone never matches
    // a space against the stored hyphen. `slugify` returning `None` (an
    // all-symbol query) just means this half of the check never fires. The
    // name's own slug is compared too, so a term slugged differently from its name
    // is found by its name's slug form: `cafe` finds a `Café` slugged `caf` before
    // accent folding.
    let needle_slug = query.q.as_deref().and_then(ferropress_core::slugify);

    let mut out = Vec::with_capacity(rows.len());
    for (id, depth) in flatten_tree(&rows) {
        let row = &rows[&id];
        if let Some(n) = needle.as_deref() {
            let plain_match =
                row.name.to_lowercase().contains(n) || row.slug.to_lowercase().contains(n);
            let slug_match = needle_slug.as_deref().is_some_and(|ns| {
                row.slug.contains(ns)
                    || ferropress_core::slugify(&row.name).is_some_and(|s| s.contains(ns))
            });
            if !plain_match && !slug_match {
                continue;
            }
        }
        out.push(TermDto {
            id,
            slug: row.slug.clone(),
            name: row.name.clone(),
            description: row.description.clone(),
            parent: row.parent,
            depth,
            count: counts.get(&id).copied().unwrap_or(0),
            rev: row.rev,
        });
    }

    // Unlike the link-candidates picker (Posts are potentially unbounded, so a missing
    // `limit` still defaults to a bounded page), an ABSENT `limit` here means "the
    // whole vocabulary" and returns everything, unchanged from this endpoint's
    // pre-existing behavior — the Terms management screen and the category checklist
    // both rely on that (a silent 50-cap would quietly hide real categories/tags past
    // it). `limit` is bounding ONLY when the caller opts in (the tag-suggestion path).
    let truncated = match query.limit {
        Some(requested) => {
            let limit = requested.clamp(1, TERM_LIST_MAX_LIMIT);
            let truncated = out.len() > limit;
            out.truncate(limit);
            truncated
        }
        None => false,
    };

    Ok(ListTermsResponse {
        terms: out,
        truncated,
    })
}

/// Live DIRECT counts for `ids`: how many PUBLISHED posts hold exactly each term. One
/// batched inverse traversal (`Term.objects`), then one batched post read to apply
/// the publish gate — a raw link count would count drafts/trashed (over-counting AND
/// leaking a draft's membership). Shared by [`list`] and [`get`].
async fn published_direct_counts(
    state: &AppState,
    ids: &[ObjectId],
) -> Result<HashMap<u64, usize>, AdminError> {
    let links_per = state
        .store
        .get_links_many(&TypeName::from(TERM_TYPE), ids, "objects")
        .await?;
    let mut post_ids: Vec<ObjectId> = links_per.iter().flatten().copied().collect();
    post_ids.sort_unstable();
    post_ids.dedup();
    let published: HashSet<ObjectId> = if post_ids.is_empty() {
        HashSet::new()
    } else {
        state
            .store
            .get_many(&TypeName::from(POST_TYPE), &post_ids)
            .await?
            .iter()
            .filter(|o| is_published(o))
            .map(|o| o.id)
            .collect()
    };
    Ok(ids
        .iter()
        .zip(&links_per)
        .map(|(id, links)| (id.0, links.iter().filter(|p| published.contains(p)).count()))
        .collect())
}
