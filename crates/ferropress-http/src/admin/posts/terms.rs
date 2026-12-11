//! A post's term assignment (the `Post.terms` M:N membership): planning a
//! save's term work up front (reads only), applying it under `taxonomy_lock`,
//! and resolving the post's terms for the client.

use std::collections::HashMap;

use ferropress_core::query::Edge;
use ferropress_core::value::{FieldMap, Object, ObjectId, TypeName, Value};
use ferropress_core::{CoreError, POST_TYPE, TAXONOMY_TYPE, TERM_TYPE};

use super::super::{AdminError, OnField, content_ops, terms as term_ops};
use super::{NewTermRequest, TermRefDto};
use crate::AppState;
use crate::fields::str_field;

// ---- term assignment (the Post.terms M:N membership) ------------------------

/// The `Post.terms` relation edge for `post_id` (the to-many M:N join to `Term`).
pub(super) fn terms_edge(post_id: ObjectId) -> Edge {
    Edge {
        type_name: TypeName::from(POST_TYPE),
        id: post_id,
        field: "terms".to_owned(),
    }
}

/// The post's current term ids (the forward `Post.terms` links).
pub(super) async fn current_terms(
    state: &AppState,
    post_id: ObjectId,
) -> Result<Vec<ObjectId>, AdminError> {
    Ok(state
        .store
        .get_links(&terms_edge(post_id))
        .await?
        .into_iter()
        .map(|(id, _)| id)
        .collect())
}

/// The validated term work a save/create applies AFTER its scalar write. Produced by
/// [`plan_terms`] (all reads, no mutation — so a bad request fails BEFORE anything
/// is written), consumed by [`apply_terms`] under `taxonomy_lock`.
pub(super) struct TermsAction {
    /// The explicit desired membership (`SaveRequest::terms`), deduped. `None` =
    /// additive: keep the current membership and add the new tags on top.
    explicit: Option<Vec<ObjectId>>,
    /// Inline tags to create-or-reuse: `(taxonomy object, display name, resolved
    /// slug)`. The authoritative reuse-vs-create decision is REMADE under the lock;
    /// this list is the validated intent.
    creates: Vec<(Object, String, String)>,
}

/// Distinguishes prospective members for the per-taxonomy `multiple` cap: a known
/// term id, or a yet-to-create tag identified by its resolved slug (a reused slug
/// collapses onto the existing id, so the count is exact, never inflated).
#[derive(PartialEq, Eq, Hash)]
pub(super) enum MemberKey {
    Id(u64),
    Slug(String),
}

/// Validate a save/create's term inputs and build the [`TermsAction`] — reads only.
///
/// Enforced here, BEFORE any mutation (the critique's ordering rule):
///   * every explicit id exists AND is a `Term` (`get(&TERM_TYPE, id)` is the type
///     assert — the link API alone would accept an arbitrary ObjectId injected into
///     `Post.terms`) and carries a taxonomy link → else 400;
///   * every inline tag names a KNOWN, FLAT taxonomy (tags-only rule) and yields a
///     valid, unreserved slug → else 400;
///   * the per-taxonomy `multiple = false` cap holds over the FULL prospective
///     membership — explicit ids (or, additively, the CURRENT membership) plus the
///     inline tags — grouped per taxonomy, because `Post.terms` is one shared edge
///     carrying every taxonomy's assignments at once (a global cap would forbid
///     tagging a categorized post) → else 400.
///
/// `post_id` is `None` on create (the additive base is empty). Returns `None` when
/// the request carries no term work at all (membership left completely untouched).
pub(super) async fn plan_terms(
    state: &AppState,
    post_id: Option<ObjectId>,
    terms: &Option<Vec<u64>>,
    new_terms: &Option<Vec<NewTermRequest>>,
) -> Result<Option<TermsAction>, AdminError> {
    let has_new = new_terms.as_ref().is_some_and(|v| !v.is_empty());
    if terms.is_none() && !has_new {
        return Ok(None);
    }

    // Explicit ids, deduped (a duplicate id is client sloppiness, not an error).
    let explicit: Option<Vec<ObjectId>> = terms.as_ref().map(|ids| {
        let mut seen = std::collections::HashSet::new();
        ids.iter()
            .filter(|id| seen.insert(**id))
            .map(|id| ObjectId(*id))
            .collect()
    });

    // The membership base the cap is checked over: the explicit set, or (additive)
    // the post's current membership.
    let base: Vec<ObjectId> = match &explicit {
        Some(ids) => ids.clone(),
        None => match post_id {
            Some(id) => current_terms(state, id).await?,
            None => Vec::new(),
        },
    };

    // Resolve each base term's taxonomy; a missing/foreign id or a taxonomy-less
    // (corrupt) term is a 400, distinct from the handler's own 404 semantics.
    let mut prospective: std::collections::HashSet<(u64, MemberKey)> =
        std::collections::HashSet::new();
    let mut tax_ids: Vec<ObjectId> = Vec::new();
    for id in &base {
        match state.store.get(&TypeName::from(TERM_TYPE), *id).await {
            Ok(_) => {}
            Err(CoreError::NotFound { .. }) => {
                return Err(
                    AdminError::BadRequest(format!("term {} does not exist", id.0))
                        .on_field("terms"),
                );
            }
            Err(e) => return Err(e.into()),
        }
        let tax = term_ops::single_link(state, TERM_TYPE, *id, "taxonomy")
            .await?
            .ok_or_else(|| AdminError::BadRequest(format!("term {} has no taxonomy", id.0)))
            .on_field("terms")?;
        prospective.insert((tax.0, MemberKey::Id(id.0)));
        tax_ids.push(tax);
    }

    // Validate the inline tags: known FLAT taxonomy + a valid slug; dedupe by
    // (taxonomy key, slug) so one request can't mint the same tag twice. A slug
    // that matches an EXISTING root term collapses onto its id (reuse) for the cap.
    let mut creates: Vec<(Object, String, String)> = Vec::new();
    let mut planned: std::collections::HashSet<(String, String)> = std::collections::HashSet::new();
    if let Some(reqs) = new_terms {
        // Cache each taxonomy's object + term rows across the loop (one request
        // usually targets one taxonomy).
        let mut taxonomies: HashMap<String, Object> = HashMap::new();
        let mut rows_cache: HashMap<u64, HashMap<u64, term_ops::TermRow>> = HashMap::new();
        for req in reqs {
            let name = req.name.trim();
            if name.is_empty() {
                return Err(AdminError::BadRequest("a new term needs a name".to_owned())
                    .on_field("new_terms"));
            }
            let key = req.taxonomy.trim().to_owned();
            if !taxonomies.contains_key(&key) {
                let tax = match term_ops::taxonomy_by_key(state, &key).await {
                    Ok(t) => t,
                    Err(AdminError::NotFound) => {
                        return Err(AdminError::BadRequest(format!("unknown taxonomy {key:?}"))
                            .on_field("new_terms"));
                    }
                    Err(e) => return Err(e),
                };
                taxonomies.insert(key.clone(), tax);
            }
            let tax = &taxonomies[&key];
            if matches!(tax.get("hierarchical"), Some(Value::Bool(true))) {
                return Err(AdminError::BadRequest(format!(
                    "inline term creation is tags-only; taxonomy {key:?} is \
                     hierarchical — use the terms endpoint"
                ))
                .on_field("new_terms"));
            }
            let slug = term_ops::resolve_term_slug(None, name).on_field("new_terms")?;
            if !planned.insert((key.clone(), slug.clone())) {
                continue; // same tag twice in one request → keep the first
            }
            if let std::collections::hash_map::Entry::Vacant(e) = rows_cache.entry(tax.id.0) {
                e.insert(term_ops::load_term_rows(state, tax.id).await?);
            }
            let reused = term_ops::reusable_root(&rows_cache[&tax.id.0], name, &slug);
            match reused {
                // Reuse collapses onto the id — exact cap counting, and the entry
                // stays in `creates` so the under-lock pass makes the final call.
                Some(id) => {
                    prospective.insert((tax.id.0, MemberKey::Id(id)));
                }
                None => {
                    // Advisory archive-path pre-check (the authoritative re-check
                    // runs under `taxonomy_lock` in `create_term_core`). This is
                    // the ONE user-input-triggerable 409 on the inline path, so it
                    // must fire HERE, before the save mutates anything — deferred
                    // to apply_terms it would strike mid-mutation and tear the
                    // save (relations persisted, scalars not, no settling event).
                    // Quoted literally, not with `{:?}`: Debug escapes combining
                    // marks (`हिन्दी` → `हिन\u{94d}दी`), and the admin SPA reads the
                    // slug back out of this message to mark its chip
                    // (`rejected_tag_slug`). A derived slug holds no `"`.
                    let path = format!("{key}/{slug}");
                    if content_ops::is_taken(state, &path, &[]).await? {
                        return Err(AdminError::Conflict(format!(
                            "the archive path \"{path}\" is already used by a post or page"
                        ))
                        .on_field("new_terms"));
                    }
                    prospective.insert((tax.id.0, MemberKey::Slug(slug.clone())));
                }
            };
            tax_ids.push(tax.id);
            creates.push((tax.clone(), name.to_owned(), slug));
        }
    }

    // The per-taxonomy `multiple` cap over the full prospective membership.
    check_multiple_cap(state, tax_ids, &prospective)
        .await
        .on_field("terms")?;

    Ok(Some(TermsAction { explicit, creates }))
}

/// Enforce the per-taxonomy `multiple = false` cap over a prospective membership
/// (grouped per taxonomy — `Post.terms` is one shared edge carrying every
/// taxonomy's assignments at once; a global cap would forbid tagging a categorized
/// post). Checked twice by design: advisorily in [`plan_terms`] (fail fast, before
/// the save mutates anything) and authoritatively in [`apply_terms`] under
/// `taxonomy_lock` — one shared fn so the two can never drift.
pub(super) async fn check_multiple_cap(
    state: &AppState,
    mut tax_ids: Vec<ObjectId>,
    prospective: &std::collections::HashSet<(u64, MemberKey)>,
) -> Result<(), AdminError> {
    tax_ids.sort_unstable();
    tax_ids.dedup();
    if tax_ids.is_empty() {
        return Ok(()); // e.g. an explicit clear (`terms: []`) — nothing to cap.
    }
    let tax_objs = state
        .store
        .get_many(&TypeName::from(TAXONOMY_TYPE), &tax_ids)
        .await?;
    for tax in &tax_objs {
        if matches!(tax.get("multiple"), Some(Value::Bool(true))) {
            continue;
        }
        let members = prospective.iter().filter(|(t, _)| *t == tax.id.0).count();
        if members > 1 {
            return Err(AdminError::BadRequest(format!(
                "taxonomy {:?} accepts a single term per post; got {members}",
                str_field(tax, "key").unwrap_or_default()
            )));
        }
    }
    Ok(())
}

/// Execute a validated [`TermsAction`] under `taxonomy_lock`, in three strict
/// stages — DECIDE, RE-VERIFY, MUTATE — so every fallible check runs before the
/// first write:
///
///  1. DECIDE (no mutation): remake each inline tag's reuse-vs-create call against
///     fresh under-lock rows — the plan's read was advisory (a concurrent create
///     between plan and apply must yield a reuse, not a duplicate-slug 409).
///  2. RE-VERIFY (no mutation): re-assert every base member id is still a live
///     Term (term deletes hold this same lock, so this is authoritative — a
///     just-deleted id 400s HERE instead of faulting mid-reconcile, the torn-save
///     class), and re-run the per-taxonomy `multiple` cap over the under-lock
///     prospective set (the ADDITIVE path's base was read outside the lock in the
///     plan; without the re-check, two concurrent additive saves can stack two
///     terms into a single-term taxonomy, both returning 200).
///  3. MUTATE: create the missing tags through the SAME
///     [`term_ops::create_term_core`] guards the admin endpoint uses (the two
///     creation paths can never diverge; each created Term settles itself via its
///     own touch), then set-reconcile `Post.terms` to the final membership.
///
/// Runs BEFORE the post's scalar write: the save's `updated_at` bump is the
/// settling Post Update for the (eventless) link work here, and ordered after it,
/// the regen loop can never bake a pre-reconcile membership. A mid-MUTATE store
/// fault leaves a partially-applied membership — the caller fires a settling event
/// (`settle_post`, or create's whole-post rollback) so it is never cache-invisible,
/// and the reconcile is idempotent, so a client retry converges (any inline tag
/// already created is simply reused).
pub(super) async fn apply_terms(
    state: &AppState,
    post_id: ObjectId,
    action: TermsAction,
) -> Result<(), AdminError> {
    let _guard = state.taxonomy_lock.lock().await;

    // 1. DECIDE: the reuse-vs-create call per inline tag (`None` = create).
    let mut rows_cache: HashMap<u64, HashMap<u64, term_ops::TermRow>> = HashMap::new();
    let mut decisions: Vec<Option<ObjectId>> = Vec::with_capacity(action.creates.len());
    for (tax, name, slug) in &action.creates {
        if let std::collections::hash_map::Entry::Vacant(e) = rows_cache.entry(tax.id.0) {
            e.insert(term_ops::load_term_rows(state, tax.id).await?);
        }
        let reused = term_ops::reusable_root(&rows_cache[&tax.id.0], name, slug).map(ObjectId);
        decisions.push(reused);
    }

    // 2. RE-VERIFY: the base membership (explicit, or — additively — the current
    // one, re-read under the lock) and the cap over the full prospective set.
    let base: Vec<ObjectId> = match &action.explicit {
        Some(ids) => ids.clone(),
        None => current_terms(state, post_id).await?,
    };
    let mut prospective: std::collections::HashSet<(u64, MemberKey)> =
        std::collections::HashSet::new();
    let mut tax_ids: Vec<ObjectId> = Vec::new();
    for id in &base {
        match state.store.get(&TypeName::from(TERM_TYPE), *id).await {
            Ok(_) => {}
            Err(CoreError::NotFound { .. }) => {
                return Err(
                    AdminError::BadRequest(format!("term {} does not exist", id.0))
                        .on_field("terms"),
                );
            }
            Err(e) => return Err(e.into()),
        }
        let tax = term_ops::single_link(state, TERM_TYPE, *id, "taxonomy")
            .await?
            .ok_or_else(|| AdminError::BadRequest(format!("term {} has no taxonomy", id.0)))
            .on_field("terms")?;
        prospective.insert((tax.0, MemberKey::Id(id.0)));
        tax_ids.push(tax);
    }
    for ((tax, _, slug), decision) in action.creates.iter().zip(&decisions) {
        match decision {
            Some(id) => prospective.insert((tax.id.0, MemberKey::Id(id.0))),
            None => prospective.insert((tax.id.0, MemberKey::Slug(slug.clone()))),
        };
        tax_ids.push(tax.id);
    }
    check_multiple_cap(state, tax_ids, &prospective)
        .await
        .on_field("terms")?;

    // 3. MUTATE: create what DECIDE resolved to create, then reconcile.
    let mut resolved_new: Vec<ObjectId> = Vec::new();
    for ((tax, name, slug), decision) in action.creates.iter().zip(&decisions) {
        match decision {
            Some(id) => resolved_new.push(*id),
            None => {
                let rows = rows_cache.get_mut(&tax.id.0).expect("cached in DECIDE");
                let (id, rev) =
                    term_ops::create_term_core(state, tax, rows, name, Some(slug), "", None)
                        .await?;
                // Keep the snapshot true for a later create in the SAME taxonomy
                // (its sibling-uniqueness check must see this one).
                rows.insert(
                    id.0,
                    term_ops::TermRow {
                        slug: slug.clone(),
                        name: name.clone(),
                        description: String::new(),
                        parent: None,
                        rev,
                    },
                );
                resolved_new.push(id);
            }
        }
    }

    let mut desired = base;
    desired.extend(resolved_new);
    desired.sort_unstable();
    desired.dedup();

    set_terms(state, post_id, &desired).await
}

/// Set-reconcile the to-MANY `Post.terms` edge to exactly `desired`: link the
/// missing targets FIRST, then unlink the removed ones — the fail-safe ordering
/// ([`set_featured`]'s, generalized to N): a mid-op fault can leave a transient
/// superset but never drops a kept term. NOT `reconcile_to_one` (which would strip
/// all-but-one member — the silent-data-loss shape the design review flagged).
pub(super) async fn set_terms(
    state: &AppState,
    post_id: ObjectId,
    desired: &[ObjectId],
) -> Result<(), AdminError> {
    let edge = terms_edge(post_id);
    let existing: Vec<ObjectId> = state
        .store
        .get_links(&edge)
        .await?
        .into_iter()
        .map(|(id, _)| id)
        .collect();
    for id in desired {
        if !existing.contains(id) {
            state.store.link(&edge, *id, FieldMap::new()).await?;
        }
    }
    for old in existing {
        if !desired.contains(&old) {
            state.store.unlink(&edge, old).await?;
        }
    }
    Ok(())
}

/// Resolve a post's assigned terms into [`TermRefDto`]s (id + live name/slug +
/// taxonomy key), sorted (taxonomy key, case-folded name, id) for a stable client
/// order. Batched: one link read + one Term read + one taxonomy-link read + one
/// Taxonomy read.
pub(super) async fn resolve_terms(
    state: &AppState,
    post_id: ObjectId,
) -> Result<Vec<TermRefDto>, AdminError> {
    let ids = current_terms(state, post_id).await?;
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let objs = state
        .store
        .get_many(&TypeName::from(TERM_TYPE), &ids)
        .await?;
    let tax_links = state
        .store
        .get_links_many(&TypeName::from(TERM_TYPE), &ids, "taxonomy")
        .await?;
    let mut tax_ids: Vec<ObjectId> = tax_links
        .iter()
        .filter_map(|l| l.first().copied())
        .collect();
    tax_ids.sort_unstable();
    tax_ids.dedup();
    let tax_keys: HashMap<u64, String> = state
        .store
        .get_many(&TypeName::from(TAXONOMY_TYPE), &tax_ids)
        .await?
        .iter()
        .map(|o| (o.id.0, str_field(o, "key").unwrap_or_default()))
        .collect();

    // Join by ID, never positionally: `get_many` silently SKIPS missing ids (and
    // sorts), while `get_links_many` returns exactly one group per INPUT id — a
    // term deleted between the two reads would shift a positional zip and label
    // surviving terms with the wrong (or no) taxonomy in this AUTHORITATIVE
    // response. Joining on id just drops the vanished term instead.
    let obj_by_id: HashMap<u64, &Object> = objs.iter().map(|o| (o.id.0, o)).collect();
    let mut out: Vec<TermRefDto> = ids
        .iter()
        .zip(&tax_links)
        .filter_map(|(id, tax)| {
            let obj = obj_by_id.get(&id.0)?;
            Some(TermRefDto {
                id: obj.id.0,
                name: str_field(obj, "name").unwrap_or_default(),
                slug: str_field(obj, "slug").unwrap_or_default(),
                taxonomy: tax
                    .first()
                    .and_then(|t| tax_keys.get(&t.0).cloned())
                    .unwrap_or_default(),
            })
        })
        .collect();
    out.sort_by(|a, b| {
        a.taxonomy
            .cmp(&b.taxonomy)
            .then(a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then(a.id.cmp(&b.id))
    });
    Ok(out)
}
