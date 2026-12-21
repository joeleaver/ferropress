//! The "add item" link-candidate picker: published Posts/Pages and live Terms.

use ferropress_core::role::Capability;
use ferropress_core::value::TypeName;
use ferropress_core::{PAGE_TYPE, POST_TYPE, TAXONOMY_TYPE};

use super::super::display::shown_at;
use super::super::model::{LinkCandidate, LinkCandidateQuery, LinkCandidatesResponse};
use super::super::store::is_published;
use crate::AppState;
use crate::admin::{AdminError, AuthedUser, terms};
use crate::fields::str_field;

/// The default number of Post candidates returned when no `limit` is given.
pub const LINK_CANDIDATE_DEFAULT_LIMIT: usize = 50;
/// The hard ceiling on Post candidates per request (a runaway-payload guard).
pub const LINK_CANDIDATE_MAX_LIMIT: usize = 200;

/// The PUBLISHED Post + Page targets for the
/// "add item" picker (`GET /admin/api/menus/link-candidates`), never drafts. Published-only BY CONSTRUCTION (an unpublished
/// target resolves to nothing at compose, so offering it would only add an item that
/// never renders) — which also means it leaks no draft slug to a role with only
/// `ManageMenus` (must-fix #12). Custom URLs cover linking anything else.
pub async fn link_candidates(
    state: &AppState,
    who: &AuthedUser,
    query: &LinkCandidateQuery,
) -> Result<LinkCandidatesResponse, AdminError> {
    who.require(Capability::ManageMenus)?;

    let needle = query
        .q
        .as_deref()
        .map(|s| s.trim().to_lowercase())
        .filter(|s| !s.is_empty());

    // Pages: return them all (few, and the hierarchy matters for choosing).
    let mut pages = collect_candidates(state, PAGE_TYPE, "page", needle.as_deref()).await?;
    pages.sort_by_key(candidate_key);

    // Posts: potentially unbounded → search-filter, then cap.
    let mut posts = collect_candidates(state, POST_TYPE, "post", needle.as_deref()).await?;
    posts.sort_by_key(candidate_key);
    let limit = query
        .limit
        .unwrap_or(LINK_CANDIDATE_DEFAULT_LIMIT)
        .clamp(1, LINK_CANDIDATE_MAX_LIMIT);
    let posts_truncated = posts.len() > limit;
    posts.truncate(limit);

    // Terms: every live term across every taxonomy (few, like Pages — return them all).
    let terms = collect_term_candidates(state, needle.as_deref()).await?;

    Ok(LinkCandidatesResponse {
        pages,
        posts,
        posts_truncated,
        terms,
    })
}

/// A deterministic sort key for a candidate (case-folded title, then id) so the order
/// is stable across requests (a bare title sort would tie-break unpredictably).
fn candidate_key(c: &LinkCandidate) -> (String, u64) {
    (c.title.to_lowercase(), c.id)
}

/// Scan `type_name`, keep every PUBLISHED row with a resolvable href, project it to a
/// [`LinkCandidate`], and (when `needle` is set) keep only those whose title or href
/// contains it (case-insensitive). Href derivation reuses the serve
/// [`href_from_fields`](ferropress_serve::content_index::href_from_fields) so the
/// picker's hrefs match exactly what compose renders (an empty-slug row → no href →
/// skipped, same as the index). The static front page is offered at `/`, where a menu links
/// it, and is still found by its own address.
async fn collect_candidates(
    state: &AppState,
    type_name: &str,
    kind: &'static str,
    needle: Option<&str>,
) -> Result<Vec<LinkCandidate>, AdminError> {
    let mut out = Vec::new();
    for obj in state.store.scan(&TypeName::from(type_name)).await? {
        if !is_published(&obj) {
            continue;
        }
        let Some(href) =
            ferropress_serve::content_index::href_from_fields(type_name, |f| str_field(&obj, f))
        else {
            continue;
        };
        let title = str_field(&obj, "title").unwrap_or_default();
        if let Some(n) = needle
            && !title.to_lowercase().contains(n)
            && !href.to_lowercase().contains(n)
        {
            continue;
        }
        out.push(LinkCandidate {
            kind,
            id: obj.id.0,
            title,
            href: shown_at(state, type_name, obj.id.0, href),
            taxonomy: None,
            depth: None,
        });
    }
    Ok(out)
}

/// Every LIVE term across every taxonomy, flat-with-depth PER taxonomy — the SAME
/// DFS/name-asc ordering + depth `terms::flatten_tree` gives the Terms admin
/// list, so the picker's indentation agrees with it. `needle`-filtered on name or href
/// (matching Pages/Posts). `href` is resolved from the LIVE [`AppState::taxonomies`]
/// snapshot — the ONE source the editor's item display (`display::resolve_item_displays`) also reads, so a picked term's
/// link can never drift from what a saved menu item later shows. A term the snapshot
/// can't yet resolve (the narrow window between a create and the taxonomy handle's
/// reload) is skipped rather than offered with a placeholder href — mirroring
/// `collect_candidates`'s own "no resolvable href → not a candidate" rule for
/// Pages/Posts, since offering it would only add a dead link.
///
/// Deliberately NOT flattened through [`candidate_key`] (case-folded title, then id):
/// that sort would scramble parent/child adjacency, making the `depth` field actively
/// misleading (a child sorted above its own parent). Taxonomies are iterated key-sorted
/// (the same determinism `list_taxonomies` gives — the store scan itself has no
/// guaranteed order) with each one's own rows in DFS/depth order; `candidate_key`
/// stays what `pages`/`posts` sort by, matching their own (non-hierarchical) shape.
async fn collect_term_candidates(
    state: &AppState,
    needle: Option<&str>,
) -> Result<Vec<LinkCandidate>, AdminError> {
    let taxonomies = state.taxonomies.current();
    let mut tax_objs = state.store.scan(&TypeName::from(TAXONOMY_TYPE)).await?;
    tax_objs.sort_by(|a, b| {
        str_field(a, "key")
            .unwrap_or_default()
            .cmp(&str_field(b, "key").unwrap_or_default())
    });

    let mut out = Vec::new();
    for tax_obj in &tax_objs {
        let key = str_field(tax_obj, "key").unwrap_or_default();
        if key.is_empty() {
            continue;
        }
        let rows = terms::load_term_rows(state, tax_obj.id).await?;
        for (id, depth) in terms::flatten_tree(&rows) {
            let Some(href) = taxonomies.archive_href(id) else {
                continue;
            };
            let row = &rows[&id];
            if let Some(n) = needle
                && !row.name.to_lowercase().contains(n)
                && !href.to_lowercase().contains(n)
            {
                continue;
            }
            out.push(LinkCandidate {
                kind: "term",
                id,
                title: row.name.clone(),
                href,
                taxonomy: Some(key.clone()),
                depth: Some(depth as u32),
            });
        }
    }
    Ok(out)
}
