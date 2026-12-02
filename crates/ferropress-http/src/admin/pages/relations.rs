//! A page's `author`/`parent`/`featured_media` edges and the author/featured
//! helpers (the Page-typed mirror of the post relations).

use ferropress_core::query::Edge;
use ferropress_core::value::{FieldMap, ObjectId, TypeName};
use ferropress_core::{CoreError, MEDIA_TYPE, PAGE_TYPE, media_url};

use super::super::{AdminError, AuthedUser};
use super::FeaturedMediaDto;
use crate::AppState;
use crate::fields::str_field;

// ---- Page-bound edge + featured/author helpers (mirror posts, Page-typed) --

pub(super) fn author_edge(id: ObjectId) -> Edge {
    Edge {
        type_name: TypeName::from(PAGE_TYPE),
        id,
        field: "author".to_owned(),
    }
}

pub(super) fn parent_edge(id: ObjectId) -> Edge {
    Edge {
        type_name: TypeName::from(PAGE_TYPE),
        id,
        field: "parent".to_owned(),
    }
}

pub(super) fn featured_edge(id: ObjectId) -> Edge {
    Edge {
        type_name: TypeName::from(PAGE_TYPE),
        id,
        field: "featured_media".to_owned(),
    }
}

/// Read a page's author id (the single `author` link), or `None` when unattributed.
pub(in crate::admin) async fn author_of(
    state: &AppState,
    page_id: ObjectId,
) -> Result<Option<ObjectId>, AdminError> {
    Ok(state
        .store
        .get_links(&author_edge(page_id))
        .await?
        .into_iter()
        .next()
        .map(|(id, _)| id))
}

/// Backfill-on-touch: attribute a legacy null-author page to `who` (an Editor+ toucher only).
/// Mirrors `posts::backfill_author` — best-effort, re-reads before writing to avoid stacking a
/// second author on the to-one relation.
pub(super) async fn backfill_author(
    state: &AppState,
    page_id: ObjectId,
    who: &AuthedUser,
    current_author: Option<ObjectId>,
) {
    if current_author.is_some() || !who.can_edit_others() {
        return;
    }
    let edge = author_edge(page_id);
    match state.store.get_links(&edge).await {
        Ok(links) if !links.is_empty() => return,
        Ok(_) => {}
        Err(e) => {
            tracing::warn!(error = %e, page_id = page_id.0, "page backfill precheck failed (skipping)");
            return;
        }
    }
    if let Err(e) = state.store.link(&edge, who.id, FieldMap::new()).await {
        tracing::warn!(error = %e, page_id = page_id.0, "failed to backfill null page author");
    }
}

/// Reconcile the to-one `featured_media` relation for a page (`None` detaches it), via the shared
/// fail-safe [`reconcile_to_one`](super::super::reconcile_to_one) helper.
pub(super) async fn set_featured(
    state: &AppState,
    page_id: ObjectId,
    media_id: Option<u64>,
) -> Result<(), AdminError> {
    super::super::reconcile_to_one(
        &state.store,
        &featured_edge(page_id),
        media_id.map(ObjectId),
    )
    .await
}

/// Resolve a page's featured image to `{id, url}`, or `None`.
pub(super) async fn resolve_featured(
    state: &AppState,
    page_id: ObjectId,
) -> Result<Option<FeaturedMediaDto>, AdminError> {
    let Some((media_id, _)) = state
        .store
        .get_links(&featured_edge(page_id))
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
