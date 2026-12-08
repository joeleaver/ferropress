//! Page-only hierarchy helpers: the `parent` self-relation, cycle checks, and
//! the materialized-`path` cascade to descendants.

use std::collections::{HashSet, VecDeque};

use ferropress_core::query::Edge;
use ferropress_core::value::{ObjectId, TypeName};
use ferropress_core::{CoreError, PAGE_TYPE};
use ferropress_serve::hierarchy::MAX_PAGE_DEPTH;
use ferropress_serve::join_page_path;

use super::super::AdminError;
use super::MAX_SUBTREE_NODES;
use super::relations::parent_edge;
use crate::AppState;
use crate::fields::str_field;

// ---- Page-only hierarchy helpers -------------------------------------------

/// Validate a requested `parent` and return the parent's materialized `path` (`None` for a
/// top-level page). Rejects a non-existent parent, a self-parent, and a re-parent that would
/// create a cycle (the page being saved must not be an ancestor of the proposed parent).
pub(super) async fn resolve_parent_path(
    state: &AppState,
    self_id: Option<ObjectId>,
    parent_id: Option<u64>,
) -> Result<Option<String>, AdminError> {
    let Some(pid) = parent_id.map(ObjectId) else {
        return Ok(None);
    };
    if Some(pid) == self_id {
        return Err(AdminError::BadRequest(
            "a page cannot be its own parent".to_owned(),
        ));
    }
    // Existence + type: `get(Page, pid)` is NotFound when the id is not a Page.
    let parent = match state.store.get(&TypeName::from(PAGE_TYPE), pid).await {
        Ok(o) => o,
        Err(CoreError::NotFound { .. }) => {
            return Err(AdminError::BadRequest(format!(
                "parent page {} does not exist",
                pid.0
            )));
        }
        Err(e) => return Err(e.into()),
    };
    // Cycle: the page being saved must not already be an ancestor of the proposed parent.
    if let Some(sid) = self_id {
        let chain = ancestor_ids(state, pid).await?;
        if chain.contains(&sid) {
            return Err(AdminError::BadRequest(
                "re-parenting there would create a cycle".to_owned(),
            ));
        }
    }
    Ok(Some(str_field(&parent, "path").unwrap_or_default()))
}

/// The ancestor id chain of `start` (inclusive), following `parent` edges upward. Bounded by a
/// visited-set + [`MAX_PAGE_DEPTH`] so a pre-existing corrupt cycle can never spin the walk.
pub(super) async fn ancestor_ids(
    state: &AppState,
    start: ObjectId,
) -> Result<Vec<ObjectId>, AdminError> {
    let mut chain = Vec::new();
    let mut seen: HashSet<ObjectId> = HashSet::new();
    let mut cur = Some(start);
    while let Some(c) = cur {
        if !seen.insert(c) || seen.len() > MAX_PAGE_DEPTH {
            break;
        }
        chain.push(c);
        cur = parent_of(state, c).await?;
    }
    Ok(chain)
}

/// Recompute every descendant's new path from the root's NEW path, breadth-first: a child's new
/// path is `parent_new_path + "/" + child_slug`. Returns `(id, old_path, new_path)` per
/// descendant (root excluded). Bounded (visited-set + [`MAX_SUBTREE_NODES`]).
pub(super) async fn recompute_descendants(
    state: &AppState,
    root: ObjectId,
    root_new_path: &str,
) -> Result<Vec<(ObjectId, String, String)>, AdminError> {
    let mut out = Vec::new();
    let mut seen: HashSet<ObjectId> = HashSet::from([root]);
    let mut queue: VecDeque<(ObjectId, String)> =
        VecDeque::from([(root, root_new_path.to_owned())]);
    while let Some((pid, p_new_path)) = queue.pop_front() {
        if out.len() > MAX_SUBTREE_NODES {
            break;
        }
        for child in children_of(state, pid).await? {
            if !seen.insert(child) {
                continue; // cycle guard
            }
            let obj = state.store.get(&TypeName::from(PAGE_TYPE), child).await?;
            let child_slug = str_field(&obj, "slug").unwrap_or_default();
            let old = str_field(&obj, "path").unwrap_or_default();
            let new = join_page_path(Some(&p_new_path), &child_slug);
            out.push((child, old, new.clone()));
            queue.push_back((child, new));
        }
    }
    Ok(out)
}

/// The direct children of `page_id` (via the `children` inverse edge).
pub(in crate::admin) async fn children_of(
    state: &AppState,
    page_id: ObjectId,
) -> Result<Vec<ObjectId>, AdminError> {
    let edge = Edge {
        type_name: TypeName::from(PAGE_TYPE),
        id: page_id,
        field: "children".to_owned(),
    };
    Ok(state
        .store
        .get_links(&edge)
        .await?
        .into_iter()
        .map(|(id, _)| id)
        .collect())
}

/// Reconcile the to-one `parent` relation to `parent_id` (`None` clears it → top-level), via the
/// shared fail-safe [`reconcile_to_one`](super::super::reconcile_to_one) helper.
pub(super) async fn set_parent(
    state: &AppState,
    page_id: ObjectId,
    parent_id: Option<u64>,
) -> Result<(), AdminError> {
    super::super::reconcile_to_one(&state.store, &parent_edge(page_id), parent_id.map(ObjectId))
        .await
}

/// The single `parent` link target of `page_id`, if any.
pub(super) async fn parent_of(
    state: &AppState,
    page_id: ObjectId,
) -> Result<Option<ObjectId>, AdminError> {
    Ok(state
        .store
        .get_links(&parent_edge(page_id))
        .await?
        .into_iter()
        .next()
        .map(|(id, _)| id))
}
