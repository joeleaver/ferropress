//! The in-memory term snapshot every guard runs over: taxonomy lookup, loading a
//! taxonomy's terms, and the pure tree predicates (sibling uniqueness, cycles, depth,
//! descendants, archive paths, display order).

use std::collections::{HashMap, HashSet};

use ferropress_core::query::{Compare, FilterSpec};
use ferropress_core::value::{Object, ObjectId, TypeName, Value};
use ferropress_core::{TAXONOMY_TYPE, TERM_TYPE};

use super::rev::rev_of;
use crate::AppState;
use crate::admin::AdminError;
use crate::fields::str_field;

/// Maximum term-hierarchy depth (root = depth 0). Bounds the archive URL's segment
/// count, the ancestor-chain walks, and the (Inc-2) TaxonomyHandle's descendant
/// traversal. Real category trees are 2-3 levels; 10 is generous headroom.
pub(super) const MAX_TERM_DEPTH: usize = 10;

/// Resolve a taxonomy by its `@unique` key → 404 when unknown.
pub(in crate::admin) async fn taxonomy_by_key(
    state: &AppState,
    key: &str,
) -> Result<Object, AdminError> {
    state
        .store
        .filter(FilterSpec {
            type_name: TypeName::from(TAXONOMY_TYPE),
            field: "key".to_owned(),
            op: Compare::Eq,
            value: Value::String(key.trim().to_owned()),
            limit: Some(1),
        })
        .await?
        .into_iter()
        .next()
        .ok_or(AdminError::NotFound)
}

/// One term row in the in-memory guard snapshot.
#[derive(Debug, Clone)]
pub(in crate::admin) struct TermRow {
    pub slug: String,
    pub name: String,
    pub description: String,
    /// Parent term id — only when the parent is a live member of the SAME taxonomy;
    /// a dangling/cross-taxonomy parent link is defensively treated as a root.
    pub parent: Option<u64>,
    /// `meta._rev` at scan time (SF12) — surfaced to the client via [`super::TermDto::rev`]
    /// so a TermEditor form can snapshot it and echo it back as
    /// [`super::UpdateTermRequest::expected_rev`].
    pub rev: i64,
}

/// Load every term of `taxonomy_id` into memory: one Term scan + two batched link
/// reads (taxonomy membership, parent). ALL integrity guards (sibling uniqueness,
/// cycles, depth, archive paths) run over this snapshot — the menus
/// whole-forest-validation discipline; terms are low-volume, so the scan is cheap
/// and the guards can't diverge from each other mid-flight.
pub(in crate::admin) async fn load_term_rows(
    state: &AppState,
    taxonomy_id: ObjectId,
) -> Result<HashMap<u64, TermRow>, AdminError> {
    let all = state.store.scan(&TypeName::from(TERM_TYPE)).await?;
    let ids: Vec<ObjectId> = all.iter().map(|o| o.id).collect();
    let taxonomies = state
        .store
        .get_links_many(&TypeName::from(TERM_TYPE), &ids, "taxonomy")
        .await?;

    let members: Vec<&Object> = all
        .iter()
        .zip(&taxonomies)
        .filter(|(_, tax)| tax.first() == Some(&taxonomy_id))
        .map(|(o, _)| o)
        .collect();
    let member_ids: Vec<ObjectId> = members.iter().map(|o| o.id).collect();
    let parents = state
        .store
        .get_links_many(&TypeName::from(TERM_TYPE), &member_ids, "parent")
        .await?;

    let member_set: HashSet<u64> = member_ids.iter().map(|id| id.0).collect();
    let mut rows = HashMap::with_capacity(members.len());
    for (obj, parent_links) in members.iter().zip(&parents) {
        let parent = parent_links
            .first()
            .map(|p| p.0)
            .filter(|p| member_set.contains(p));
        rows.insert(
            obj.id.0,
            TermRow {
                slug: str_field(obj, "slug").unwrap_or_default(),
                name: str_field(obj, "name").unwrap_or_default(),
                description: str_field(obj, "description").unwrap_or_default(),
                parent,
                rev: rev_of(obj),
            },
        );
    }
    Ok(rows)
}

/// Every term's computed archive path, across ALL taxonomies — the REVERSE
/// direction of the archive-path collision guard. Term create/update/delete refuse
/// a term path landing on a live post/page ([`content_ops::is_taken`]); the page
/// create/save handlers call THIS to refuse a page path landing on a live term
/// archive, holding `hierarchy_lock` → `redirect_lock` → `taxonomy_lock` (the one
/// lock order, see [`AppState::taxonomy_lock`]) so the check and their row commit are
/// atomic against a term write. One direction alone leaves the collision state
/// reachable by simply creating the page second. Posts need no such check: a post
/// slug is a single segment, an archive path always `{key}/…` (≥ 2 segments).
///
/// [`content_ops::is_taken`]: crate::admin::content_ops::is_taken
pub(in crate::admin) async fn all_term_archive_paths(
    state: &AppState,
) -> Result<HashSet<String>, AdminError> {
    let mut out = HashSet::new();
    for tax in state.store.scan(&TypeName::from(TAXONOMY_TYPE)).await? {
        let key = str_field(&tax, "key").unwrap_or_default();
        if key.is_empty() {
            continue; // corrupt row — no key means no archive namespace
        }
        let rows = load_term_rows(state, tax.id).await?;
        for id in rows.keys() {
            out.insert(archive_path(&key, &rows, *id));
        }
    }
    Ok(out)
}

/// Whether another sibling (same `parent`) already holds `slug`, excluding `exclude`
/// (the caller's own id on an update).
pub(super) fn sibling_slug_taken(
    rows: &HashMap<u64, TermRow>,
    parent: Option<u64>,
    slug: &str,
    exclude: Option<u64>,
) -> bool {
    rows.iter()
        .any(|(id, row)| Some(*id) != exclude && row.parent == parent && row.slug == slug)
}

/// A sibling (same `parent`) whose NAME slugifies as `name` does — the term a new
/// one of that name would duplicate, as [`reusable_root`] would reuse it for an
/// inline tag. Catches what [`sibling_slug_taken`] cannot: a term slugged
/// differently from its name (a slug of the author's own, or one made before
/// accents were folded, `Café` slugged `caf`). WordPress refuses a second term of
/// the same name under one parent likewise.
pub(super) fn sibling_named_like<'a>(
    rows: &'a HashMap<u64, TermRow>,
    parent: Option<u64>,
    name: &str,
) -> Option<&'a TermRow> {
    let wanted = ferropress_core::slugify(name)?;
    rows.values().find(|row| {
        row.parent == parent && ferropress_core::slugify(&row.name).as_deref() == Some(&wanted)
    })
}

/// The root term a new inline tag slugged `slug` reuses instead of being created:
/// [`ferropress_core::reusable_term`] over the taxonomy's root terms (its stored slug
/// first, else the lowest-id term whose name slugifies to `slug`). The ONE reuse
/// rule of the post save's plan and apply passes, and the one the admin SPA's tag
/// chips predict with.
pub(in crate::admin) fn reusable_root(rows: &HashMap<u64, TermRow>, slug: &str) -> Option<u64> {
    ferropress_core::reusable_term(
        slug,
        rows.iter()
            .filter(|(_, row)| row.parent.is_none())
            .map(|(id, row)| (*id, row.slug.as_str(), row.name.as_str())),
    )
}

/// `candidate` is `term` itself or one of its ancestors — the cycle predicate for a
/// re-parent ("may I put `term` under `candidate`?" must be NO when candidate sits
/// inside term's own subtree, i.e. term is an ancestor-or-self of candidate).
pub(super) fn is_ancestor_or_self(rows: &HashMap<u64, TermRow>, term: u64, candidate: u64) -> bool {
    let mut cur = Some(candidate);
    let mut seen = HashSet::new();
    while let Some(id) = cur {
        if id == term {
            return true;
        }
        if !seen.insert(id) {
            return false; // pre-existing cycle in stored data → stop walking
        }
        cur = rows.get(&id).and_then(|r| r.parent);
    }
    false
}

/// A term's depth (root = 0), cycle-guarded (a corrupt stored cycle yields the walk
/// length rather than hanging).
pub(super) fn depth_of(rows: &HashMap<u64, TermRow>, id: u64) -> usize {
    let mut depth = 0;
    let mut cur = rows.get(&id).and_then(|r| r.parent);
    let mut seen = HashSet::from([id]);
    while let Some(p) = cur {
        if !seen.insert(p) {
            break;
        }
        depth += 1;
        cur = rows.get(&p).and_then(|r| r.parent);
    }
    depth
}

/// Height of the subtree rooted at `id` (a leaf = 0): how much depth budget the
/// subtree consumes below its root when the root moves.
pub(super) fn subtree_height(rows: &HashMap<u64, TermRow>, id: u64) -> usize {
    descendants_of(rows, id)
        .into_iter()
        .map(|d| depth_of(rows, d))
        .max()
        .map(|max| max.saturating_sub(depth_of(rows, id)))
        .unwrap_or(0)
}

/// Every descendant of `id` (children, grandchildren, …), cycle-guarded.
pub(super) fn descendants_of(rows: &HashMap<u64, TermRow>, id: u64) -> Vec<u64> {
    let mut out = Vec::new();
    let mut frontier = vec![id];
    let mut seen = HashSet::from([id]);
    while let Some(cur) = frontier.pop() {
        for (child, row) in rows {
            if row.parent == Some(cur) && seen.insert(*child) {
                out.push(*child);
                frontier.push(*child);
            }
        }
    }
    out
}

/// The term's public archive PATH KEY (no leading slash): the taxonomy key followed
/// by the root→term slug chain, e.g. `category/fiction/space-opera`. Cycle-guarded.
pub(super) fn archive_path(taxonomy_key: &str, rows: &HashMap<u64, TermRow>, id: u64) -> String {
    let mut segments = Vec::new();
    let mut cur = Some(id);
    let mut seen = HashSet::new();
    while let Some(t) = cur {
        if !seen.insert(t) {
            break;
        }
        match rows.get(&t) {
            Some(row) => {
                segments.push(row.slug.clone());
                cur = row.parent;
            }
            None => break,
        }
    }
    segments.push(taxonomy_key.to_owned());
    segments.reverse();
    segments.join("/")
}

/// Flatten the snapshot into DFS (id, depth) order: roots first, siblings sorted by
/// case-folded name (id tiebreak — the pinned name-asc ordering; Term has no ordinal
/// column). Orphaned/cyclic rows that no root-walk reaches are appended at depth 0
/// rather than dropped (the menus assemble_tree/M2 discipline: a listing must never
/// hide a live row). Admin-wide: also the ordering [`crate::admin::menus`]'s term
/// link-candidates use, so the picker's depth-indent agrees with the Terms admin list.
pub(in crate::admin) fn flatten_tree(rows: &HashMap<u64, TermRow>) -> Vec<(u64, usize)> {
    let mut children: HashMap<Option<u64>, Vec<u64>> = HashMap::new();
    for (id, row) in rows {
        children.entry(row.parent).or_default().push(*id);
    }
    for list in children.values_mut() {
        list.sort_by(|a, b| {
            let (ra, rb) = (&rows[a], &rows[b]);
            ra.name
                .to_lowercase()
                .cmp(&rb.name.to_lowercase())
                .then(a.cmp(b))
        });
    }

    let mut out = Vec::with_capacity(rows.len());
    let mut visited = HashSet::new();
    let mut stack: Vec<(u64, usize)> = children
        .get(&None)
        .map(|roots| roots.iter().rev().map(|id| (*id, 0)).collect())
        .unwrap_or_default();
    while let Some((id, depth)) = stack.pop() {
        if !visited.insert(id) {
            continue;
        }
        out.push((id, depth));
        if let Some(kids) = children.get(&Some(id)) {
            for kid in kids.iter().rev() {
                stack.push((*kid, depth + 1));
            }
        }
    }
    // Unreachable rows (orphaned by a dangling parent that ISN'T in this taxonomy,
    // or a stored cycle): surface them as roots so nothing silently disappears.
    let mut stray: Vec<u64> = rows
        .keys()
        .filter(|id| !visited.contains(id))
        .copied()
        .collect();
    stray.sort_by(|a, b| {
        rows[a]
            .name
            .to_lowercase()
            .cmp(&rows[b].name.to_lowercase())
            .then(a.cmp(b))
    });
    out.extend(stray.into_iter().map(|id| (id, 0)));
    out
}
