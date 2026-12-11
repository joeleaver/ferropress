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

/// Create a term after running EVERY integrity guard. The single creation path —
/// the admin [`create`] operation AND the post save's inline tag creation both funnel
/// here, so the guards can never diverge. The caller MUST hold
/// [`AppState::redirect_lock`] and then [`AppState::taxonomy_lock`], and pass a fresh
/// [`load_term_rows`] snapshot for the target taxonomy (the uniqueness check reads it).
///
/// Steps: resolve + validate the slug (shape, reserved set), parent guards
/// (hierarchical-only, exists, depth), per-sibling uniqueness of the slug and (as
/// WordPress) of the name, archive-path collision with content, no administrator's
/// redirect from a URL the archive will answer at (as a post or page create refuses
/// one), then create → link `taxonomy` (orphan-rollback) → link `parent`
/// (orphan-rollback) → [`touch_term`] (the settling event AFTER the eventless links) →
/// retire the automatic redirects from the archive's URLs (a term renamed away from
/// this path left them; the new archive owns it now, as a new post or page does).
pub(in crate::admin) async fn create_term_core(
    state: &AppState,
    taxonomy: &Object,
    rows: &HashMap<u64, TermRow>,
    name: &str,
    slug: Option<&str>,
    description: &str,
    parent: Option<u64>,
) -> Result<(ObjectId, i64), AdminError> {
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

    let mut fields: FieldMap = FieldMap::new();
    fields.insert("slug".to_owned(), Value::String(slug));
    fields.insert("name".to_owned(), Value::String(name.to_owned()));
    fields.insert(
        "description".to_owned(),
        Value::String(description.to_owned()),
    );
    fields.insert(
        "plaintext".to_owned(),
        Value::String(term_plaintext(name, description)),
    );
    fields.insert("meta".to_owned(), Value::Json(serde_json::json!({})));
    let id = state
        .store
        .create(&TypeName::from(TERM_TYPE), fields)
        .await?;

    // Link the owning taxonomy; a term without one is corrupt, so roll the orphan
    // back on failure (the posts.rs author-link discipline).
    if let Err(e) = state
        .store
        .link(&term_edge(id, "taxonomy"), taxonomy.id, FieldMap::new())
        .await
    {
        rollback_term(state, id).await;
        return Err(e.into());
    }
    if let Some(parent) = parent
        && let Err(e) = state
            .store
            .link(&term_edge(id, "parent"), ObjectId(parent), FieldMap::new())
            .await
    {
        rollback_term(state, id).await;
        return Err(e.into());
    }

    // Settle: the Create event races the eventless taxonomy/parent links above; one
    // trailing scalar Update guarantees the (Inc-2) handle reload sees them. Its
    // return is this term's first real rev (0 -> 1) — propagated so the create
    // response can echo it (SF12) without a second store read.
    let rev = touch_term(state, id).await?;

    // The archive is live at its URLs now: an automatic redirect from one (left by a
    // term renamed away from this path) must not mask it, nor carry a page past its
    // last one to the renamed archive.
    archive_urls::retire_auto_redirects(state, &path).await?;

    Ok((id, rev))
}

/// Best-effort delete of a just-created term whose link work failed (never leave a
/// taxonomy-less orphan).
async fn rollback_term(state: &AppState, id: ObjectId) {
    if let Err(e) = delete_retiring_id(state.store.as_ref(), &TypeName::from(TERM_TYPE), id).await {
        tracing::error!(
            error = %e,
            term_id = id.0,
            "failed to roll back orphan term after link failure"
        );
    }
}
