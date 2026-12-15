//! Term delete: WP-faithful child re-homing, guarded like every other move.

use std::collections::HashMap;

use ferropress_core::id_fence::delete_retiring_id;
use ferropress_core::role::Capability;
use ferropress_core::value::{ObjectId, TypeName};
use ferropress_core::{TAXONOMY_TYPE, TERM_TYPE};

use super::super::fields::{single_link, term_edge};
use super::super::rev::touch_term;
use super::super::tree::{archive_path, descendants_of, load_term_rows, sibling_slug_taken};
use crate::AppState;
use crate::admin::{AdminError, AuthedUser, content_ops, reconcile_to_one};
use crate::fields::str_field;

/// Delete a term (`ManageTerms`; `DELETE /admin/api/terms/{id}`) under `taxonomy_lock`.
/// Child handling is WP-faithful (`wp_delete_term`): the children are RE-PARENTED to the deleted
/// term's OWN parent first; for a root term that means becoming roots, which the
/// SDL default (`parent @on_delete(remove)` unlinks, never cascades — proven in
/// the store tests) already produces without any re-link. Every post's membership
/// link is dropped (`Post.terms @on_delete(remove)`). [`AdminError::NotFound`] for a
/// term that never existed.
///
/// Re-homing changes every child's (parent, slug) pair AND shortens its (and its
/// whole subtree's) archive path — the same moves [`fn@super::update`] guards — so delete runs
/// the same checks over the simulated post-delete tree and 409s (naming the
/// offending child) rather than silently violating per-sibling uniqueness or
/// landing a promoted archive path on a live post/page, a manual redirect or a site
/// file. Delete must not be the one mutation that can break the invariants every other
/// mutation enforces.
pub async fn delete(state: &AppState, who: &AuthedUser, id: u64) -> Result<(), AdminError> {
    who.require(Capability::ManageTerms)?;

    // Lock order: `AppState::redirect_lock` → `taxonomy_lock`, as create and update take
    // them. Re-homing moves archives to new URLs, and what may answer there (a manual
    // redirect, a site file) is checked and written under the redirect lock.
    let _redirects = state.redirect_lock.lock().await;
    let _guard = state.taxonomy_lock.lock().await;
    state
        .store
        .get(&TypeName::from(TERM_TYPE), ObjectId(id))
        .await?;

    // A taxonomy-less term is corrupt data (create links one, cascade deletes it);
    // deleting it can only help — skip the guards and just drop it.
    let (rows, taxonomy_key) = match single_link(state, TERM_TYPE, ObjectId(id), "taxonomy").await?
    {
        Some(tid) => {
            let taxonomy = state.store.get(&TypeName::from(TAXONOMY_TYPE), tid).await?;
            (
                load_term_rows(state, tid).await?,
                str_field(&taxonomy, "key").unwrap_or_default(),
            )
        }
        None => (HashMap::new(), String::new()),
    };

    let new_parent = rows.get(&id).and_then(|r| r.parent);
    let children: Vec<u64> = rows
        .iter()
        .filter(|(_, row)| row.parent == Some(id))
        .map(|(cid, _)| *cid)
        .collect();

    if !children.is_empty() {
        // Simulate the post-delete tree: the term gone, its children re-homed.
        let mut next = rows.clone();
        next.remove(&id);
        for cid in &children {
            if let Some(row) = next.get_mut(cid) {
                row.parent = new_parent;
            }
        }
        // (a) Each re-homed child's slug must stay unique among its NEW siblings.
        // (The children were already unique among THEMSELVES as siblings of the
        // deleted term; only clashes with the new parent's existing children can
        // arise.) Depth can only shrink, so no depth re-check is needed.
        for cid in &children {
            let child_slug = next[cid].slug.clone();
            if sibling_slug_taken(&next, new_parent, &child_slug, Some(*cid)) {
                return Err(AdminError::Conflict(format!(
                    "deleting this term would move its child {child_slug:?} next to \
                     an existing sibling with the same slug — re-slug or re-parent \
                     the child first"
                )));
            }
        }
        // (b) Every re-homed subtree's archive path shortens by one segment — none
        // may land on a live post/page (the same shadow guard create/update run).
        let mut moved: Vec<u64> = children.clone();
        for cid in &children {
            moved.extend(descendants_of(&next, *cid));
        }
        let mut new_keys = Vec::with_capacity(moved.len());
        for term in moved {
            let path = archive_path(&taxonomy_key, &next, term);
            if content_ops::is_taken(state, &path, &[]).await? {
                return Err(AdminError::Conflict(format!(
                    "deleting this term would move a child's archive path to \
                     {path:?}, which is already used by a post or page — re-slug \
                     or re-parent the child first"
                )));
            }
            new_keys.push(path);
        }
        // (c) Nor may a moved archive answer where a manual redirect starts or a site
        // file is served: the checks create and update run on the URLs they move to.
        let keys: Vec<&str> = new_keys.iter().map(String::as_str).collect();
        super::archive_urls::ensure_no_manual_redirects(state, &keys).await?;
        // Re-home the children BEFORE the delete (only needed when the term has a
        // parent — a root term's children reach the same end state via the SDL
        // `@on_delete(remove)`). The re-links are eventless, but the Term Delete
        // event below fires AFTER them and settles the (Inc-2) handle reload.
        if new_parent.is_some() {
            for cid in &children {
                if let Err(e) = reconcile_to_one(
                    &state.store,
                    &term_edge(ObjectId(*cid), "parent"),
                    new_parent.map(ObjectId),
                )
                .await
                {
                    settle_children(state, &children).await;
                    return Err(e);
                }
            }
        }
    }

    // Retired, never reused: a menu item, a widget or an agent naming this term by id
    // must not come to mean the next term created (`ferropress_core::id_fence`).
    if let Err(e) = delete_retiring_id(
        state.store.as_ref(),
        &TypeName::from(TERM_TYPE),
        ObjectId(id),
    )
    .await
    {
        // The delete would have been the settling event for the eventless re-links
        // above — without it they'd stay invisible to the (Inc-2) live handle.
        settle_children(state, &children).await;
        return Err(e.into());
    }
    Ok(())
}

/// Best-effort settle of re-homed children after a delete-path fault: the parent
/// re-links are eventless, and the Term Delete that would have settled them never
/// fired — touch each child so the (Inc-2) live handle still reloads onto the
/// committed state. Failures are logged, never mask the original error.
async fn settle_children(state: &AppState, children: &[u64]) {
    for cid in children {
        if let Err(e) = touch_term(state, ObjectId(*cid)).await {
            tracing::error!(
                error = ?e,
                term_id = cid,
                "failed to settle a re-homed child term after a delete fault"
            );
        }
    }
}
