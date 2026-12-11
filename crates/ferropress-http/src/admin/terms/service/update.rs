//! Term update: the full desired state, re-checking every moved archive path.

use ferropress_core::role::Capability;
use ferropress_core::value::{FieldMap, ObjectId, TypeName, Value};
use ferropress_core::{TAXONOMY_TYPE, TERM_TYPE};

use super::super::fields::{
    bool_field, single_link, term_edge, term_plaintext, validate_term_slug,
};
use super::super::model::{TermRef, UpdateTermRequest};
use super::super::rev::{bumped_meta, rev_of};
use super::super::tree::{
    MAX_TERM_DEPTH, archive_path, depth_of, descendants_of, is_ancestor_or_self, load_term_rows,
    sibling_named, sibling_slug_taken, subtree_height,
};
use super::archive_urls;
use crate::AppState;
use crate::admin::{AdminError, AuthedUser, content_ops, reconcile_to_one};
use crate::fields::str_field;

/// Update a term to the full desired state (`ManageTerms`; `PUT /admin/api/terms/{id}`)
/// under `redirect_lock` then `taxonomy_lock`. A slug change or re-parent MOVES the term's
/// archive path — and every descendant's — so the collision guard re-checks the whole
/// subtree, and each old archive URL is redirected to the new one ([`super::archive_urls`]).
pub async fn update(
    state: &AppState,
    who: &AuthedUser,
    id: u64,
    body: &UpdateTermRequest,
) -> Result<TermRef, AdminError> {
    who.require(Capability::ManageTerms)?;

    let name = body.name.trim().to_owned();
    if name.is_empty() {
        return Err(AdminError::BadRequest("a term needs a name".to_owned()));
    }

    // Lock order: `AppState::redirect_lock` → `taxonomy_lock`. The redirect lock is held from
    // the manual-redirect check below until the move's redirects are recorded, as a post or
    // page move holds it (`admin::redirects::service`, "Concurrency").
    let _redirects = state.redirect_lock.lock().await;
    let _guard = state.taxonomy_lock.lock().await;
    let current = state
        .store
        .get(&TypeName::from(TERM_TYPE), ObjectId(id))
        .await?;

    // SF12 lost-update guard: checked ATOMICALLY under `taxonomy_lock` (the same
    // lock every other integrity check in this handler already runs under), right
    // after the fresh read and before ANY other work — a stale `expected_rev`
    // refuses the whole write rather than silently reverting a rename/re-parent
    // that happened elsewhere since the client's form was loaded. `None` (an
    // older/other client) skips the check — today's last-write-wins behavior,
    // never a NEW hazard, only one an opted-in client closes.
    if let Some(expected) = body.expected_rev {
        let current_rev = rev_of(&current);
        if expected != current_rev {
            return Err(AdminError::Conflict(
                "this term changed elsewhere — reload and re-apply".to_owned(),
            ));
        }
    }

    let taxonomy_id = single_link(state, TERM_TYPE, ObjectId(id), "taxonomy")
        .await?
        .ok_or_else(|| {
            // A term with no taxonomy link is corrupt (create links it, cascade
            // deletes it) — refuse to compound the damage through this path.
            AdminError::Internal(ferropress_core::CoreError::Store(format!(
                "term {id} has no taxonomy link"
            )))
        })?;
    let taxonomy = state
        .store
        .get(&TypeName::from(TAXONOMY_TYPE), taxonomy_id)
        .await?;
    let taxonomy_key = str_field(&taxonomy, "key").unwrap_or_default();
    let hierarchical = bool_field(&taxonomy, "hierarchical");

    let slug = match body
        .slug
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(s) => validate_term_slug(s)?,
        None => str_field(&current, "slug").unwrap_or_default(),
    };

    let rows = load_term_rows(state, taxonomy_id).await?;
    let old_parent = rows.get(&id).and_then(|r| r.parent);
    let old_slug = str_field(&current, "slug").unwrap_or_default();
    // Whether this write moves the term in the path namespace at all. A name/
    // description-only edit keeps (slug, parent) — and therefore every archive
    // path — byte-identical, so the collision guards below are SKIPPED for it:
    // re-checking an UNCHANGED path would let an externally-arising occupant (or
    // pre-existing corrupt data) permanently brick ordinary edits of this term.
    let path_moved = slug != old_slug || body.parent != old_parent;

    // Parent guards (same rules as create, plus the self/descendant cycle check and
    // the moved-subtree depth budget).
    if let Some(parent) = body.parent {
        if !hierarchical {
            return Err(AdminError::BadRequest(format!(
                "taxonomy {taxonomy_key:?} is flat; its terms cannot have a parent"
            )));
        }
        if parent == id {
            return Err(AdminError::BadRequest(
                "a term cannot be its own parent".to_owned(),
            ));
        }
        if !rows.contains_key(&parent) {
            return Err(AdminError::BadRequest(format!(
                "parent term {parent} does not exist in taxonomy {taxonomy_key:?}"
            )));
        }
        if is_ancestor_or_self(&rows, id, parent) {
            return Err(AdminError::BadRequest(
                "cannot re-parent a term under its own descendant".to_owned(),
            ));
        }
        let new_depth = depth_of(&rows, parent) + 1;
        if new_depth + subtree_height(&rows, id) > MAX_TERM_DEPTH {
            return Err(AdminError::BadRequest(format!(
                "term hierarchy exceeds the maximum depth of {MAX_TERM_DEPTH}"
            )));
        }
    }

    // A rename or re-parent onto a sibling's name is refused, as creating a second term
    // of that name is (`create_term_core`): a name is one term among its siblings, which
    // is what a new inline tag of that name is matched against. Only checked when this
    // write changes the name or the parent, so an existing pair of same-named siblings
    // (a deliberate one, created with a slug of its own, or imported) stays editable.
    let old_name = str_field(&current, "name").unwrap_or_default();
    let renamed = !ferropress_core::same_term_name(&old_name, &name);
    if (renamed || body.parent != old_parent)
        && let Some(twin) = sibling_named(&rows, body.parent, &name, Some(id))
    {
        return Err(AdminError::Conflict(format!(
            "a sibling term named \"{}\" (slug \"{}\") already exists",
            twin.name, twin.slug
        )));
    }

    // The archive paths this write moves (the term's and every descendant's), old → new.
    let mut archive_moves = Vec::new();
    let mut next_tree = None;
    if path_moved {
        // Per-sibling uniqueness under the DESIRED parent, excluding self.
        if sibling_slug_taken(&rows, body.parent, &slug, Some(id)) {
            return Err(AdminError::Conflict(format!(
                "a sibling term with the slug {slug:?} already exists"
            )));
        }

        // The term's archive path — and every descendant's — after this write.
        // Simulate the post-write tree and collision-check each moved path against
        // the permalink namespace (a Page at `category/news` must not be shadowed).
        let mut next = rows.clone();
        if let Some(row) = next.get_mut(&id) {
            row.slug = slug.clone();
            row.parent = body.parent;
        }
        let mut moved: Vec<u64> = vec![id];
        moved.extend(descendants_of(&next, id));
        for &term in &moved {
            let path = archive_path(&taxonomy_key, &next, term);
            if content_ops::is_taken(state, &path, &[]).await? {
                return Err(AdminError::Conflict(format!(
                    "the archive path \"{path}\" is already used by a post or page"
                )));
            }
        }
        archive_moves = archive_urls::archive_moves(&taxonomy_key, &rows, &next, &moved);
        let new_keys: Vec<&str> = archive_moves.iter().map(|m| m.new.as_str()).collect();
        archive_urls::ensure_no_manual_redirects(state, &new_keys).await?;
        if !archive_moves.is_empty() {
            next_tree = Some(next);
        }
    }

    // Relation work FIRST, the scalar update LAST — the posts.rs save discipline:
    // the parent re-link is eventless (link/unlink put nothing on the store feed), so the
    // scalar Update below doubles as the settling event, fired only AFTER the link
    // work committed. A re-link fault here leaves the term entirely UNTOUCHED
    // (old parent, old slug) instead of the reverse order's unvalidated
    // (old-parent, new-slug) stranding.
    if body.parent != old_parent {
        reconcile_to_one(
            &state.store,
            &term_edge(ObjectId(id), "parent"),
            body.parent.map(ObjectId),
        )
        .await?;
    }

    // SF12: bump meta._rev in the SAME patch (no extra store round-trip — `current`
    // is already in hand) so THIS write itself advances the precondition token;
    // without this, `expected_rev` could never actually detect two concurrent
    // updates racing each other (they'd both read the same starting rev).
    let (meta, new_rev) = bumped_meta(&current);

    let mut patch: FieldMap = FieldMap::new();
    patch.insert("slug".to_owned(), Value::String(slug.clone()));
    patch.insert("name".to_owned(), Value::String(name.clone()));
    patch.insert(
        "description".to_owned(),
        Value::String(body.description.clone()),
    );
    patch.insert(
        "plaintext".to_owned(),
        Value::String(term_plaintext(&name, &body.description)),
    );
    patch.insert("meta".to_owned(), Value::Json(meta));
    // The scalar write IS the settling event (one real Term Update after the link
    // work — no separate touch needed). If it faults after a successful re-link,
    // revert the link so the term is never stranded at the unvalidated
    // (new-parent, old-slug) combination; both link ops are eventless, so a
    // successful revert is a net zero the live handle never needs to see.
    if let Err(e) = state
        .store
        .update(&TypeName::from(TERM_TYPE), ObjectId(id), patch)
        .await
    {
        if body.parent != old_parent
            && let Err(revert) = reconcile_to_one(
                &state.store,
                &term_edge(ObjectId(id), "parent"),
                old_parent.map(ObjectId),
            )
            .await
        {
            tracing::error!(
                error = ?revert,
                term_id = id,
                "failed to revert the parent re-link after a scalar-update fault; \
                 the term is stranded at (new parent, old slug) until a retry"
            );
        }
        return Err(e.into());
    }

    // The move is written: its old URLs forward to the new ones.
    if let Some(next) = next_tree {
        archive_urls::record(state, &taxonomy_key, &next, &archive_moves).await?;
    }

    Ok(TermRef {
        id,
        slug,
        name,
        parent: body.parent,
        rev: new_rev,
    })
}
