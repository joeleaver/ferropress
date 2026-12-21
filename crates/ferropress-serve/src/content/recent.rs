//! A page template's `recent_posts`: the site's newest published posts, for a template whose
//! `[page_templates]` entry opts in with a count (see [`crate::page_templates`]).
//!
//! The rows are the post listing's ([`CachedHomePost`], shaped by the same
//! [`to_cached_home_posts`] and composed by the same [`post_summaries`]), so an entry carries
//! everything a listing row does, its whole body and its read-more lead included.
//!
//! **Where they live, and how they stay true.** The rows are never baked into a page's own
//! envelope: which template a page renders with, and so whether it lists posts and how many,
//! is decided by the theme rendering it, and a theme switch evicts nothing. Instead the newest
//! `n` posts are one shared cache entry per count, [`recent_posts_cache_key`]`(n)`, built on the
//! first request that needs it and composed into the page live, as the chrome is. The key
//! lives inside the home-pagination subtree ([`crate::HOME_PAGINATION_CACHE_PREFIX`]), so the
//! regen loop's blunt eviction of the post listing, which every change that can reshape a
//! listing row already performs (any post change: a publish, an edit, a redate, an unpublish,
//! a trash or a delete; a plugin config or form change a listed post bakes; the typography
//! setting, which evicts everything), refreshes these rows too, with no new rule to keep in
//! step. A page's own envelope is untouched by a post change, and a page whose template lists
//! no posts never reads this entry.

use super::*;
use crate::HOME_PAGINATION_CACHE_PREFIX;

/// The prerender-cache key of the newest `count` published posts, as a page template's
/// `recent_posts` lists them: `…/page/recent/{count}.json`, in the home-pagination subtree so
/// every listing eviction covers it. `page` is a reserved top-level slug, so no permalink can
/// collide with it, and its `.json` suffix keeps it apart from the listing pages beside it.
pub(crate) fn recent_posts_cache_key(count: usize) -> BlobKey {
    BlobKey(format!(
        "{HOME_PAGINATION_CACHE_PREFIX}/recent/{count}.json"
    ))
}

/// The cached rows of [`recent_posts_cache_key`]. `deny_unknown_fields` (and each row's own
/// body-format check) make a blob of another shape a miss that is rebuilt, never served.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CachedRecentPosts {
    /// The newest published posts, newest first, at most the count the key names.
    pub rows: Vec<CachedHomePost>,
}

/// Where a single page's render gets its `recent_posts` rows, when its template lists them:
/// the store and block renderer to build them with, and on the cache-first serving path the
/// prerender cache to read them from and fill. The uncached paths (a draft preview,
/// [`resolve_path`]) build them each time.
#[derive(Clone, Copy)]
pub(crate) struct RecentPostsSource<'a> {
    pub(crate) store: &'a Arc<dyn RhypeStore>,
    pub(crate) custom: &'a dyn CustomBlockRenderer,
    pub(crate) cache: Option<&'a RenderTicket>,
}

impl<'a> RecentPostsSource<'a> {
    /// Rows built from `store` each time they are asked for.
    pub(crate) fn uncached(
        store: &'a Arc<dyn RhypeStore>,
        custom: &'a dyn CustomBlockRenderer,
    ) -> Self {
        Self {
            store,
            custom,
            cache: None,
        }
    }

    /// Rows read from `cache` when it holds them, else built and filled into it.
    pub(crate) fn cached(
        store: &'a Arc<dyn RhypeStore>,
        custom: &'a dyn CustomBlockRenderer,
        cache: &'a RenderTicket,
    ) -> Self {
        Self {
            store,
            custom,
            cache: Some(cache),
        }
    }

    /// The newest `count` published posts as listing rows, newest first.
    ///
    /// Cache-first when this source has a cache: a hit is served with no store read; a miss,
    /// a blob of another shape or a failed read builds the rows from the store, and the fill is
    /// best-effort (a failed write is logged and the rows are still served), as a listing
    /// page's is. A store fault building them fails the page, as it fails a listing.
    pub(crate) async fn rows(
        &self,
        settings: &SiteSettings,
        count: usize,
    ) -> Result<Vec<CachedHomePost>, CoreError> {
        let key = recent_posts_cache_key(count);
        if let Some(cache) = self.cache {
            match cache.get(&key).await {
                Ok(bytes) => match serde_json::from_slice::<CachedRecentPosts>(&bytes) {
                    Ok(cached) => return Ok(cached.rows),
                    Err(e) => {
                        tracing::warn!(count, error = %e, "cached recent posts not in the current format; rebuilding");
                    }
                },
                Err(CoreError::NotFound { .. }) => {}
                Err(e) => {
                    tracing::warn!(count, error = %e, "reading cached recent posts failed; rebuilding");
                }
            }
        }
        let rows = build_recent_posts(self.store, self.custom, settings, count).await?;
        if let Some(cache) = self.cache {
            let cached = CachedRecentPosts { rows };
            match serde_json::to_vec(&cached) {
                Ok(bytes) => {
                    if let Err(e) = cache.fill(&key, bytes).await {
                        tracing::warn!(count, error = %e, "caching recent posts failed; serving them uncached");
                    }
                }
                Err(e) => {
                    tracing::warn!(count, error = %e, "could not serialize recent posts for the cache");
                }
            }
            return Ok(cached.rows);
        }
        Ok(rows)
    }
}

/// Build the newest `count` published posts' listing rows from the store: the galley's own
/// query and row shaping ([`recent_published_posts`], [`to_cached_home_posts`]), from offset 0.
pub(crate) async fn build_recent_posts(
    store: &Arc<dyn RhypeStore>,
    custom: &dyn CustomBlockRenderer,
    settings: &SiteSettings,
    count: usize,
) -> Result<Vec<CachedHomePost>, CoreError> {
    let (published, links, _total) = recent_published_posts(store, 0, count).await?;
    to_cached_home_posts(store, &published, &links, custom, Bake::of(settings)).await
}
