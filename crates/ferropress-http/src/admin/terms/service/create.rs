//! Term creation: the admin create operation and the shared creation core the post
//! save's inline tag creation funnels through too, so the guards can never diverge.

use std::collections::HashMap;

use ferropress_core::TERM_TYPE;
use ferropress_core::id_fence::delete_retiring_id;
use ferropress_core::role::Capability;
use ferropress_core::value::{FieldMap, Object, ObjectId, TypeName, Value};

use super::super::fields::{bool_field, resolve_term_slug, term_edge, term_plaintext};
use super::super::model::{CreateTermRequest, TermRef};
use super::super::rev::touch_term;
use super::super::tree::{
    MAX_TERM_DEPTH, TermRow, archive_path, depth_of, load_term_rows, sibling_named,
    sibling_slug_taken, taxonomy_by_key,
};
use super::archive_urls;
use crate::AppState;
use crate::admin::{AdminError, AuthedUser, content_ops};
use crate::fields::str_field;

/// Create a term (`ManageTerms`, Editor+; `POST /admin/api/terms`) under
/// `redirect_lock` then `taxonomy_lock`, through `create_term_core`. An unknown taxonomy
/// key is [`AdminError::NotFound`].
pub async fn create(
    state: &AppState,
    who: &AuthedUser,
    body: &CreateTermRequest,
) -> Result<TermRef, AdminError> {
    who.require(Capability::ManageTerms)?;

    let taxonomy = taxonomy_by_key(state, &body.taxonomy).await?;

    // Lock order: `AppState::redirect_lock` → `taxonomy_lock`. The redirect lock is held
    // from the new archive's manual-redirect check until its automatic redirects are
    // retired, as a post or page create holds it; the taxonomy lock serializes the
    // uniqueness/guard pre-checks + the create so two concurrent creates can't both
    // pass (Term.slug is not engine-unique).
    let _redirects = state.redirect_lock.lock().await;
    let _guard = state.taxonomy_lock.lock().await;
    let rows = load_term_rows(state, taxonomy.id).await?;
    let (id, rev) = create_term_core(
        state,
        &taxonomy,
        &rows,
        &body.name,
        body.slug.as_deref(),
        &body.description,
        body.parent,
    )
    .await?;

    Ok(TermRef {
        id: id.0,
        slug: resolve_term_slug(body.slug.as_deref(), &body.name)?,
        name: body.name.trim().to_owned(),
        parent: body.parent,
        rev,
    })
}

/// A new term that passed every guard of [`check_new_term`]: what [`insert_new_term`]
/// writes. Only [`check_new_term`] makes one, so no term is written unchecked.
pub(in crate::admin) struct CheckedTerm {
    name: String,
    slug: String,
    description: String,
    parent: Option<u64>,
    /// The archive's path key (`category/fiction`).
    path: String,
}

/// Create a term after running EVERY integrity guard: [`check_new_term`], then
/// [`insert_new_term`]. The admin [`create`] operation comes through here, and the post
/// save's inline tag creation through the same two halves (checking every new tag before
/// it writes any), so the guards can never diverge. The caller MUST hold
/// [`AppState::redirect_lock`] and then [`AppState::taxonomy_lock`], and pass a fresh
/// [`load_term_rows`] snapshot for the target taxonomy (the uniqueness check reads it).
async fn create_term_core(
    state: &AppState,
    taxonomy: &Object,
    rows: &HashMap<u64, TermRow>,
    name: &str,
    slug: Option<&str>,
    description: &str,
    parent: Option<u64>,
) -> Result<(ObjectId, i64), AdminError> {
    let term = check_new_term(state, taxonomy, rows, name, slug, description, parent).await?;
    insert_new_term(state, taxonomy, &term).await
}

/// Every guard a new term must pass, writing nothing: resolve + validate the slug (shape,
/// reserved set), parent guards (hierarchical-only, exists, depth), per-sibling uniqueness
/// of the slug and (as WordPress) of the name, archive-path collision with content, and
/// no administrator's redirect from a URL the archive will answer at (as a post or page
/// create refuses one). Same lock and snapshot contract as [`create_term_core`]: what it
/// checked stays true only while the caller holds both locks.
pub(in crate::admin) async fn check_new_term(
    state: &AppState,
    taxonomy: &Object,
    rows: &HashMap<u64, TermRow>,
    name: &str,
    slug: Option<&str>,
    description: &str,
    parent: Option<u64>,
) -> Result<CheckedTerm, AdminError> {
    let name = name.trim();
    if name.is_empty() {
        return Err(AdminError::BadRequest("a term needs a name".to_owned()));
    }
    let taxonomy_key = str_field(taxonomy, "key").unwrap_or_default();
    let slug_arg = slug;
    let slug = resolve_term_slug(slug, name)?;

    if let Some(parent) = parent {
        if !bool_field(taxonomy, "hierarchical") {
            return Err(AdminError::BadRequest(format!(
                "taxonomy {taxonomy_key:?} is flat; its terms cannot have a parent"
            )));
        }
        if !rows.contains_key(&parent) {
            return Err(AdminError::BadRequest(format!(
                "parent term {parent} does not exist in taxonomy {taxonomy_key:?}"
            )));
        }
        // The new term is a leaf: its depth is parent's + 1.
        if depth_of(rows, parent) + 1 > MAX_TERM_DEPTH {
            return Err(AdminError::BadRequest(format!(
                "term hierarchy exceeds the maximum depth of {MAX_TERM_DEPTH}"
            )));
        }
    }

    if sibling_slug_taken(rows, parent, &slug, None) {
        return Err(AdminError::Conflict(format!(
            "a sibling term with the slug {slug:?} already exists"
        )));
    }
    // A second term of the same name under one parent, as WordPress's
    // `wp_insert_term` refuses it: unless the caller gave a slug of its own (a
    // deliberate second term of that name; a slug already taken is refused above).
    let slug_given = slug_arg.is_some_and(|s| !s.trim().is_empty());
    let named_twin = if slug_given {
        None
    } else {
        sibling_named(rows, parent, name, None)
    };
    if let Some(twin) = named_twin {
        return Err(AdminError::Conflict(format!(
            "a sibling term named \"{}\" (slug \"{}\") already exists",
            twin.name, twin.slug
        )));
    }

    // The new term's public archive path must not shadow existing content.
    let path = match parent {
        Some(p) => format!("{}/{slug}", archive_path(&taxonomy_key, rows, p)),
        None => format!("{taxonomy_key}/{slug}"),
    };
    if content_ops::is_taken(state, &path, &[]).await? {
        return Err(AdminError::Conflict(format!(
            "the archive path \"{path}\" is already used by a post or page"
        )));
    }
    // Nor may it answer at a URL an administrator's redirect starts from.
    archive_urls::ensure_no_manual_redirects(state, &[path.as_str()]).await?;

    Ok(CheckedTerm {
        name: name.to_owned(),
        slug,
        description: description.to_owned(),
        parent,
        path,
    })
}

/// Write a [`CheckedTerm`] into `taxonomy`, the taxonomy it was checked in: create → link
/// `taxonomy` → link `parent` → [`touch_term`] (the settling event AFTER the eventless
/// links) → retire the automatic redirects from the archive's URLs (a term renamed away
/// from this path left them; the new archive owns it now, as a new post or page does).
/// Returns the new term's id and its first rev. Under the locks [`check_new_term`] ran
/// under, held since.
///
/// A store fault after the create rolls the term back (best effort, logged) and answers
/// the fault, so an error never stands for a term that was in fact created. (The automatic
/// redirects a faulted retirement already removed stay removed: they were from URLs the
/// archive was taking, and a redirect is never put back from memory.)
pub(in crate::admin) async fn insert_new_term(
    state: &AppState,
    taxonomy: &Object,
    term: &CheckedTerm,
) -> Result<(ObjectId, i64), AdminError> {
    let mut fields: FieldMap = FieldMap::new();
    fields.insert("slug".to_owned(), Value::String(term.slug.clone()));
    fields.insert("name".to_owned(), Value::String(term.name.clone()));
    fields.insert(
        "description".to_owned(),
        Value::String(term.description.clone()),
    );
    fields.insert(
        "plaintext".to_owned(),
        Value::String(term_plaintext(&term.name, &term.description)),
    );
    fields.insert("meta".to_owned(), Value::Json(serde_json::json!({})));
    let id = state
        .store
        .create(&TypeName::from(TERM_TYPE), fields)
        .await?;

    match finish_new_term(state, taxonomy, term, id).await {
        Ok(rev) => Ok((id, rev)),
        Err(e) => {
            rollback_term(state, id).await;
            Err(e)
        }
    }
}

/// What [`insert_new_term`] does after the create, each step a fault the caller answers by
/// rolling the term back.
async fn finish_new_term(
    state: &AppState,
    taxonomy: &Object,
    term: &CheckedTerm,
    id: ObjectId,
) -> Result<i64, AdminError> {
    // Link the owning taxonomy: a term without one is corrupt (the posts.rs author-link
    // discipline).
    state
        .store
        .link(&term_edge(id, "taxonomy"), taxonomy.id, FieldMap::new())
        .await?;
    if let Some(parent) = term.parent {
        state
            .store
            .link(&term_edge(id, "parent"), ObjectId(parent), FieldMap::new())
            .await?;
    }

    // Settle: the Create event races the eventless taxonomy/parent links above; one
    // trailing scalar Update guarantees the (Inc-2) handle reload sees them. Its
    // return is this term's first real rev (0 -> 1) — propagated so the create
    // response can echo it (SF12) without a second store read.
    let rev = touch_term(state, id).await?;

    // The archive is live at its URLs now: an automatic redirect from one (left by a
    // term renamed away from this path) must not mask it, nor carry a page past its
    // last one to the renamed archive.
    archive_urls::retire_auto_redirects(state, &term.path).await?;

    Ok(rev)
}

/// Best-effort delete of a just-created term whose follow-up work faulted: never leave a
/// taxonomy-less orphan, nor answer an error for a term that exists. The delete is itself
/// an event, so the live handle settles on the term being gone.
async fn rollback_term(state: &AppState, id: ObjectId) {
    if let Err(e) = delete_retiring_id(state.store.as_ref(), &TypeName::from(TERM_TYPE), id).await {
        tracing::error!(
            error = %e,
            term_id = id.0,
            "failed to roll back a just-created term after a fault"
        );
    }
}
