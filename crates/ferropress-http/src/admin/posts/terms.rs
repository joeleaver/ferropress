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

/// What one inline tag of a save resolves to.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum InlineTag {
    /// An existing root term, reused.
    Existing(u64),
    /// The tag created for an earlier inline tag of the same save (its index in
    /// [`TermsAction::creates`]): the two are one tag.
    Earlier(usize),
    /// A new term.
    New,
}

/// An inline tag as [`apply_terms`] writes it: an [`InlineTag`] whose new term passed
/// every guard of a term create.
enum CheckedTag {
    Existing(u64),
    Earlier(usize),
    New(term_ops::CheckedTerm),
}

/// Decide what each inline tag of a save (`creates`, in request order) resolves to,
/// against `rows_of(taxonomy id)`, the taxonomy's terms. Each is decided by the one reuse
/// rule ([`ferropress_core::reusable_term`]: stored slug first, else the same name) over
/// the taxonomy's root terms AND the tags this save creates before it, so a save of
/// several tags ends exactly as saving them one at a time would: `Cafe` after a `Café`
/// that reused a term slugged `caf` is a tag of its own, and `C#` after a new `C++`
/// (both slugged `c`) is that same new tag, as it would be on the next save.
fn decide_inline_tags<'a>(
    creates: &[(Object, String, String)],
    rows_of: impl Fn(u64) -> &'a HashMap<u64, term_ops::TermRow>,
) -> Vec<InlineTag> {
    /// A reuse candidate: an existing term ranks before one this save creates, so a
    /// name shared by both resolves to the existing term (lowest id first).
    #[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
    enum Candidate {
        Existing(u64),
        Earlier(usize),
    }
    let mut out: Vec<InlineTag> = Vec::with_capacity(creates.len());
    for (tax, name, slug) in creates {
        let rows = rows_of(tax.id.0);
        let existing = rows
            .iter()
            .filter(|(_, row)| row.parent.is_none())
            .map(|(id, row)| {
                (
                    Candidate::Existing(*id),
                    row.slug.as_str(),
                    row.name.as_str(),
                )
            });
        let earlier = creates
            .iter()
            .zip(&out)
            .enumerate()
            .filter(|(_, ((t, _, _), decided))| t.id == tax.id && **decided == InlineTag::New)
            .map(|(i, ((_, n, s), _))| (Candidate::Earlier(i), s.as_str(), n.as_str()));
        out.push(
            match ferropress_core::reusable_term(name, slug, existing.chain(earlier)) {
                Some(Candidate::Existing(id)) => InlineTag::Existing(id),
                Some(Candidate::Earlier(i)) => InlineTag::Earlier(i),
                None => InlineTag::New,
            },
        );
    }
    out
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

    // Validate the inline tags: known FLAT taxonomy + a valid slug. Then decide each
    // ([`decide_inline_tags`]): one that reuses an EXISTING root term collapses onto
    // its id for the cap, and one that is the same tag as an earlier one of this
    // request onto that one, so one request never mints a tag twice.
    let mut creates: Vec<(Object, String, String)> = Vec::new();
    let mut rows_cache: HashMap<u64, HashMap<u64, term_ops::TermRow>> = HashMap::new();
    if let Some(reqs) = new_terms {
        // Cache each taxonomy's object + term rows across the loop (one request
        // usually targets one taxonomy).
        let mut taxonomies: HashMap<String, Object> = HashMap::new();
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
            if let std::collections::hash_map::Entry::Vacant(e) = rows_cache.entry(tax.id.0) {
                e.insert(term_ops::load_term_rows(state, tax.id).await?);
            }
            creates.push((tax.clone(), name.to_owned(), slug));
        }
    }
    let decisions = decide_inline_tags(&creates, |tax| &rows_cache[&tax]);
    for ((tax, _, slug), decision) in creates.iter().zip(&decisions) {
        match decision {
            // Reuse collapses onto the id — exact cap counting, and the entry stays in
            // `creates` so the under-lock pass makes the final call.
            InlineTag::Existing(id) => {
                prospective.insert((tax.id.0, MemberKey::Id(*id)));
            }
            // The same member as the earlier tag (already counted, by its slug).
            InlineTag::Earlier(i) => {
                prospective.insert((tax.id.0, MemberKey::Slug(creates[*i].2.clone())));
            }
            InlineTag::New => {
                // Advisory archive-path pre-check (the authoritative re-check runs
                // under the locks in `apply_terms`, before it writes any tag). These
                // are the user-input-triggerable 409s on the inline path, so they fire
                // HERE, before the save or create does anything: a post create writes
                // the post before `apply_terms`, and would have to roll it back.
                // Quoted literally, not
                // with `{:?}`: Debug escapes combining marks (`हिन्दी` →
                // `हिन\u{94d}दी`), and the admin SPA reads the slug back out of this
                // message to mark its chip (`rejected_tag_slug`). A derived slug
                // holds no `"`.
                let key = str_field(tax, "key").unwrap_or_default();
                let path = format!("{key}/{slug}");
                if content_ops::is_taken(state, &path, &[]).await? {
                    return Err(AdminError::Conflict(format!(
                        "the archive path \"{path}\" is already used by a post or page"
                    ))
                    .on_field("new_terms"));
                }
                // Nor may the new archive answer at a URL an administrator's redirect
                // starts from. The caller holds `redirect_lock` from before this plan
                // until the tags are created, so no such redirect can appear between.
                term_ops::ensure_archive_urls_free(state, &[path.as_str()])
                    .await
                    .on_field("new_terms")?;
                prospective.insert((tax.id.0, MemberKey::Slug(slug.clone())));
            }
        }
        tax_ids.push(tax.id);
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
/// first write. When the action has inline tags, the caller holds
/// `AppState::redirect_lock` (taken before [`plan_terms`]), as a term create
/// requires:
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
///     terms into a single-term taxonomy, both returning 200), and run every guard
///     of a term create ([`term_ops::check_new_term`], the admin endpoint's own) on
///     each tag DECIDE resolved to create — including one the plan resolved to reuse,
///     whose term was deleted since — so a clash refuses the save before any tag is
///     written.
///  3. MUTATE: write the checked tags ([`term_ops::insert_new_term`], the admin
///     endpoint's own write; each created Term settles itself via its own touch),
///     then set-reconcile `Post.terms` to the final membership.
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

    // 1. DECIDE: the reuse-vs-create call per inline tag.
    let mut rows_cache: HashMap<u64, HashMap<u64, term_ops::TermRow>> = HashMap::new();
    for (tax, _, _) in &action.creates {
        if let std::collections::hash_map::Entry::Vacant(e) = rows_cache.entry(tax.id.0) {
            e.insert(term_ops::load_term_rows(state, tax.id).await?);
        }
    }
    let decisions = decide_inline_tags(&action.creates, |tax| &rows_cache[&tax]);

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
        let member = match decision {
            InlineTag::Existing(id) => MemberKey::Id(*id),
            InlineTag::Earlier(i) => MemberKey::Slug(action.creates[*i].2.clone()),
            InlineTag::New => MemberKey::Slug(slug.clone()),
        };
        prospective.insert((tax.id.0, member));
        tax_ids.push(tax.id);
    }
    check_multiple_cap(state, tax_ids, &prospective)
        .await
        .on_field("terms")?;

    // Every tag DECIDE resolved to create passes every guard of a term create now, before
    // the first one is written. The plan checked only the tags IT resolved to create: one
    // it reused may have been deleted since (a term delete doesn't take `redirect_lock`),
    // and its archive URLs were never checked. Checked here, a clash is a refusal with
    // nothing written; checked in the middle of MUTATE, it would strike after earlier tags
    // were created and tear the save. Each is checked against the snapshot as DECIDE read
    // it: a `New` tag differs in slug AND name from every earlier `New` one of this save
    // (else it would be `Earlier`), so the tags created before it can't change its result.
    let mut checked: Vec<CheckedTag> = Vec::with_capacity(decisions.len());
    for ((tax, name, slug), decision) in action.creates.iter().zip(&decisions) {
        checked.push(match *decision {
            InlineTag::Existing(id) => CheckedTag::Existing(id),
            InlineTag::Earlier(i) => CheckedTag::Earlier(i),
            InlineTag::New => {
                let rows = &rows_cache[&tax.id.0];
                CheckedTag::New(
                    term_ops::check_new_term(state, tax, rows, name, Some(slug), "", None)
                        .await
                        .on_field("new_terms")?,
                )
            }
        });
    }

    // 3. MUTATE: create what DECIDE resolved to create, then reconcile.
    // Each inline tag's term, by its index in `creates` (an `Earlier` one names a
    // lower index, resolved before it).
    let mut resolved_new: Vec<ObjectId> = Vec::with_capacity(action.creates.len());
    for ((tax, _, _), tag) in action.creates.iter().zip(&checked) {
        match tag {
            CheckedTag::Existing(id) => resolved_new.push(ObjectId(*id)),
            CheckedTag::Earlier(i) => resolved_new.push(resolved_new[*i]),
            CheckedTag::New(term) => {
                let (id, _rev) = term_ops::insert_new_term(state, tax, term).await?;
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
