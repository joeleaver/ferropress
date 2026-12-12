//! A post's single-valued relations: its `author` (ownership) and its
//! `featured_media` image, plus the settling update that keeps a torn relation
//! save visible to the regen loop.

use std::collections::HashMap;

use ferropress_core::query::Edge;
use ferropress_core::value::{FieldMap, Object, ObjectId, TypeName, Value, now_millis};
use ferropress_core::{CoreError, MEDIA_TYPE, POST_TYPE, media_url};

use super::super::{AdminError, AuthedUser};
use super::{FeaturedMediaDto, effective_time};
use crate::AppState;
use crate::fields::str_field;

/// The `Post.featured_media` relation edge for `post_id` (a to-one link to a `Media`).
pub(super) fn featured_edge(post_id: ObjectId) -> Edge {
    Edge {
        type_name: TypeName::from(POST_TYPE),
        id: post_id,
        field: "featured_media".to_owned(),
    }
}

/// The `Post.author` relation edge for `post_id` (a to-one link to a `User`).
pub(super) fn author_edge(post_id: ObjectId) -> Edge {
    Edge {
        type_name: TypeName::from(POST_TYPE),
        id: post_id,
        field: "author".to_owned(),
    }
}

/// Read a post's author id (the single `author` to-one link), or `None` when the post
/// is unattributed — a CLI-seeded or pre-attribution legacy row. This is the ownership
/// signal every per-author gate reads (incl. the preview route, hence `pub(super)`).
pub(in crate::admin) async fn author_of(
    state: &AppState,
    post_id: ObjectId,
) -> Result<Option<ObjectId>, AdminError> {
    Ok(state
        .store
        .get_links(&author_edge(post_id))
        .await?
        .into_iter()
        .next()
        .map(|(author_id, _)| author_id))
}

/// Backfill-on-touch: stamp `who` as the author of `post_id` when it currently has
/// none. Guarded two ways up front — it no-ops when the caller already saw an author
/// (`current_author.is_some()`) and when the toucher may only edit their OWN content
/// (`!who.can_edit_others()`), so a lower role can never claim an orphaned post (they
/// are already denied by `require_post_access` before reaching here; this is
/// belt-and-suspenders).
///
/// Before writing, it RE-READS the author link, for two reasons: the `current_author`
/// snapshot can be stale (in `save` a whole update runs between that read and here),
/// and the to-one `author` link is NOT cardinality-enforced by the store — `link`
/// appends a second edge rather than replacing one (the reason [`set_featured`] must
/// unlink the old target). Skipping when an edge already exists therefore avoids
/// stacking a second author on a post another concurrent touch just attributed, and
/// never overwrites a real author. The only residual is a truly simultaneous
/// double-backfill of the SAME orphan (the same narrow race `set_featured` accepts);
/// it self-limits because a post is backfilled at most once in its life.
///
/// Best-effort throughout: any store error is logged, never surfaced. The read or save
/// it rides on still succeeds, and the next touch retries.
pub(super) async fn backfill_author(
    state: &AppState,
    post_id: ObjectId,
    who: &AuthedUser,
    current_author: Option<ObjectId>,
) {
    if current_author.is_some() || !who.can_edit_others() {
        return;
    }
    let edge = author_edge(post_id);
    match state.store.get_links(&edge).await {
        // Attributed since the caller's read (a real author, or a concurrent backfill):
        // do NOT add a second edge to the to-one relation.
        Ok(links) if !links.is_empty() => return,
        Ok(_) => {}
        Err(e) => {
            tracing::warn!(error = %e, post_id = post_id.0, "backfill precheck failed (skipping)");
            return;
        }
    }
    if let Err(e) = state.store.link(&edge, who.id, FieldMap::new()).await {
        tracing::warn!(
            error = %e,
            post_id = post_id.0,
            "failed to backfill null author (will retry on next touch)"
        );
    }
}

/// Resolve a post's featured image to `{id, url}`, or `None` when it has none.
/// `featured_media` is a to-one relation, so we take the single link. `Media` is
/// `@on_delete(remove)` from this edge, so the link can't dangle — but a missing
/// target is treated as "no featured image" rather than erroring the whole read.
pub(super) async fn resolve_featured(
    state: &AppState,
    post_id: ObjectId,
) -> Result<Option<FeaturedMediaDto>, AdminError> {
    let Some((media_id, _)) = state
        .store
        .get_links(&featured_edge(post_id))
        .await?
        .into_iter()
        .next()
    else {
        return Ok(None);
    };
    match state.store.get(&TypeName::from(MEDIA_TYPE), media_id).await {
        Ok(media) => Ok(Some(FeaturedMediaDto {
            id: media_id.0,
            url: media_url(&str_field(&media, "uuid").unwrap_or_default()),
        })),
        Err(CoreError::NotFound { .. }) => Ok(None),
        Err(e) => Err(e.into()),
    }
}

/// Fail with a `BadRequest` if no `Media` has id `media_id` (so an author can't
/// feature a non-existent image, and a bad id is caught BEFORE any mutation).
pub(in crate::admin) async fn ensure_media_exists(
    state: &AppState,
    media_id: u64,
) -> Result<(), AdminError> {
    match state
        .store
        .get(&TypeName::from(MEDIA_TYPE), ObjectId(media_id))
        .await
    {
        Ok(_) => Ok(()),
        Err(CoreError::NotFound { .. }) => Err(featured_missing(media_id)),
        Err(e) => Err(e.into()),
    }
}

fn featured_missing(media_id: u64) -> AdminError {
    AdminError::BadRequest(format!("featured_media {media_id} does not exist"))
        .on_field("featured_media")
}

/// Link `edge` (a post's or page's `featured_media`) to `media_id`. Media deleted since
/// the caller checked it ([`ensure_media_exists`]) fails the link, answered as that check
/// answers; the store makes the link and a delete of the media exclusive, and once the
/// link is in, the media's delete is refused (`@on_delete(deny)`).
pub(in crate::admin) async fn link_featured(
    state: &AppState,
    edge: &Edge,
    media_id: u64,
) -> Result<(), AdminError> {
    match state
        .store
        .link(edge, ObjectId(media_id), FieldMap::new())
        .await
    {
        Err(CoreError::NotFound { type_name, .. }) if type_name == MEDIA_TYPE => {
            Err(featured_missing(media_id))
        }
        other => Ok(other?),
    }
}

/// Reconcile a post's or page's to-one `featured_media` relation (`edge`) to `media_id`.
/// The target's existence is validated by the caller before this runs, so this only
/// performs the link churn (a target deleted since is answered as the check answers it:
/// [`link_featured`]). `media_id == None` clears the featured image.
///
/// This can't be atomic (the store has no transaction spanning two link ops), so it's
/// ordered to fail SAFE: it links the NEW target FIRST, then removes any OTHER (old)
/// links. A fault during the link leaves the existing featured image intact rather
/// than dropping it; the residual worst case (a link succeeds but the subsequent
/// unlink faults) is a transient extra link a retry cleans up. The early return skips
/// all of this — and its failure window — when the relation already matches.
pub(in crate::admin) async fn set_featured_edge(
    state: &AppState,
    edge: &Edge,
    media_id: Option<u64>,
) -> Result<(), AdminError> {
    let existing = state.store.get_links(edge).await?;
    // Already exactly the requested target (the common "keep" case): nothing to do.
    if existing.len() == 1 && Some(existing[0].0.0) == media_id {
        return Ok(());
    }
    if let Some(mid) = media_id {
        link_featured(state, edge, mid).await?;
    }
    for (old, _) in existing {
        if Some(old.0) != media_id {
            state.store.unlink(edge, old).await?;
        }
    }
    Ok(())
}

/// [`set_featured_edge`] for post `post_id`.
pub(super) async fn set_featured(
    state: &AppState,
    post_id: ObjectId,
    media_id: Option<u64>,
) -> Result<(), AdminError> {
    set_featured_edge(state, &featured_edge(post_id), media_id).await
}

/// Best-effort settling event after a relation fault mid-save: re-emit the post's
/// CURRENT effective timestamp (value-unchanged — an `update()` emits its event
/// regardless, the create-settle precedent) so any relation work that DID commit
/// before the fault is re-baked/evicted by the regen loop. Without this, a torn
/// save would be event-INVISIBLE: link/unlink emit nothing, the failed save never
/// reaches its scalar write, and e.g. a persisted featured-image change would
/// diverge from the baked envelope indefinitely while the client believes the save
/// was rejected wholesale. A failure here is logged, never masks the original error.
pub(super) async fn settle_post(state: &AppState, id: ObjectId, current: &Object) {
    let mut patch: FieldMap = HashMap::new();
    patch.insert(
        "updated_at".to_owned(),
        Value::DateTime(effective_time(current).unwrap_or_else(now_millis)),
    );
    if let Err(e) = state
        .store
        .update(&TypeName::from(POST_TYPE), id, patch)
        .await
    {
        tracing::error!(
            error = %e,
            post_id = id.0,
            "failed to emit the settling update after a relation fault; any \
             committed link work stays cache-invisible until the next save"
        );
    }
}
