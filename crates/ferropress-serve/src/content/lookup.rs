//! Published-entity lookup and the field/relation readers the builders share.

use super::*;

/// Resolve a request path key to the PUBLISHED entity behind it, returning its store
/// type-name ([`POST_TYPE`] or [`PAGE_TYPE`]) and the materialized object.
///
/// The `path_key` is the request path with its leading/trailing `/` trimmed (see
/// [`slug_from_path`]) — a single segment (`"about"`) or a nested page path
/// (`"about/team"`). The resolution rule:
///
///   * A **nested** path (contains `/`) can only be a `Page`: posts are always flat
///     (served at a single-segment `/<slug>`), and a page's full public path is stored
///     in its `path` scalar (materialized from its ancestor-slug chain).
///   * A **single-segment** path resolves a published `Post` by `slug` FIRST (the v1
///     precedence), then a top-level published `Page` by `path` (whose `path` equals
///     its own slug).
///
/// `Ok(None)` means no published entity matched (callers map that to a 404). An empty
/// key never matches (the site root is the front page, not a permalink).
///
/// Shared by [`build_page`] (page rendering) and the island comment API, so a comment
/// can only ever attach to — and be listed for — content that is actually publicly
/// served, under ONE definition of "published at this path".
pub async fn resolve_published_entity(
    store: &Arc<dyn RhypeStore>,
    path_key: &str,
) -> Result<Option<(&'static str, Object)>, CoreError> {
    if path_key.is_empty() {
        return Ok(None);
    }
    // Posts are flat: only a single-segment path can name a Post, and it wins over a
    // top-level page at the same key (the established precedence).
    if !path_key.contains('/')
        && let Some(obj) = find_published(store, POST_TYPE, "slug", path_key).await?
    {
        return Ok(Some((POST_TYPE, obj)));
    }
    // A page (top-level or nested) is addressed by its materialized `path`.
    if let Some(obj) = find_published(store, PAGE_TYPE, "path", path_key).await? {
        return Ok(Some((PAGE_TYPE, obj)));
    }
    Ok(None)
}

/// The PUBLISHED `Page` with this id, for a caller that names the page itself rather than the
/// path it is at (the comments of a static front page, [`crate::comment_target`]). `Ok(None)`
/// when there is none, or it isn't published: the same gate as [`resolve_published_entity`].
pub async fn published_page_by_id(
    store: &Arc<dyn RhypeStore>,
    id: u64,
) -> Result<Option<Object>, CoreError> {
    match store.get(&TypeName::from(PAGE_TYPE), ObjectId(id)).await {
        Ok(page) => Ok(is_published(&page).then_some(page)),
        Err(CoreError::NotFound { .. }) => Ok(None),
        Err(e) => Err(e),
    }
}

/// Look up a single PUBLISHED object of `type_name` by an exact indexed `field` value
/// (`"slug"` for a Post, `"path"` for a Page).
///
/// Runs the indexed single-predicate `filter` (`field == value`, limit 1) the engine
/// fast-paths, then gates on `status == "published"` in Rust. The status gate is a
/// second Rust check rather than a second predicate because the engine filter is
/// single-predicate (compound predicates are caller-composed); for a `limit 1` hit a
/// one-row post-filter is cheaper than a second scan.
pub(super) async fn find_published(
    store: &Arc<dyn RhypeStore>,
    type_name: &str,
    field: &str,
    value: &str,
) -> Result<Option<Object>, CoreError> {
    let hits = store
        .filter(FilterSpec {
            type_name: TypeName::from(type_name),
            field: field.to_owned(),
            op: Compare::Eq,
            value: Value::String(value.to_owned()),
            limit: Some(1),
        })
        .await?;

    match hits.into_iter().next() {
        Some(obj) if is_published(&obj) => Ok(Some(obj)),
        _ => Ok(None),
    }
}

/// Published iff the `status` field is the string `"published"`
/// (== [`Status::Published`]`.as_str()`; statuses are stored as plain strings).
///
/// `pub(crate)` so the regen loop can apply the SAME publish gate the read path
/// uses when it re-`get`s a changed object (a draft/unpublished entity must be
/// evicted from the cache, not regenerated).
pub(crate) fn is_published(obj: &Object) -> bool {
    matches!(obj.get("status"), Some(Value::String(s)) if s == Status::Published.as_str())
}

/// A single field read as a `String` (empty when absent or not a string).
///
/// `pub(crate)` so the feed builder ([`crate::feed`]) reads a post's scalar
/// title/slug/uuid/excerpt through the SAME accessor the permalink envelope uses.
pub(crate) fn str_field(obj: &Object, field: &str) -> String {
    match obj.get(field) {
        Some(Value::String(s)) => s.clone(),
        _ => String::new(),
    }
}

/// Resolve an object's `featured_media` relation to the [`FeaturedImage`] pages show.
pub(super) async fn featured_image(
    store: &Arc<dyn RhypeStore>,
    type_name: &str,
    id: ObjectId,
) -> Option<FeaturedImage> {
    let media_id = single_link(store, type_name, id, "featured_media").await?;
    let media = store
        .get(&TypeName::from(MEDIA_TYPE), media_id)
        .await
        .ok()?;
    FeaturedImage::of_media(&media)
}

/// The first target of a to-one relation `field` on `(type_name, id)`, if linked.
pub(super) async fn single_link(
    store: &Arc<dyn RhypeStore>,
    type_name: &str,
    id: ObjectId,
    field: &str,
) -> Option<ObjectId> {
    let edge = Edge {
        type_name: TypeName::from(type_name),
        id,
        field: field.to_owned(),
    };
    store
        .get_links(&edge)
        .await
        .ok()?
        .into_iter()
        .next()
        .map(|(target, _)| target)
}

/// Every target id of a to-many relation `field` on `(type_name, id)` (empty when unlinked
/// OR on a read fault — a term-chip miss must degrade the page, never fail it, matching
/// [`featured_image`]'s best-effort discipline).
pub(super) async fn multi_link(
    store: &Arc<dyn RhypeStore>,
    type_name: &str,
    id: ObjectId,
    field: &str,
) -> Vec<u64> {
    let edge = Edge {
        type_name: TypeName::from(type_name),
        id,
        field: field.to_owned(),
    };
    store
        .get_links(&edge)
        .await
        .map(|links| links.into_iter().map(|(target, _)| target.0).collect())
        .unwrap_or_default()
}
