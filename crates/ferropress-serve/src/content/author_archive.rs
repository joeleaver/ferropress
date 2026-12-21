//! Author archives: `/author/{slug}` lists the published posts of the author whose author slug
//! (`ferropress_core::author_slug`) is `slug`, newest first — WordPress's address for them. Paged
//! like every listing (`/author/{slug}/page/2`), with a feed of its own
//! ([`crate::feed::serve_author_feed`]), and turned off by `reading.author_archives`.
//!
//! **Precedence.** Ranked as the date archives are: tried LAST, after the redirect table and
//! the permalink lookup miss, so a page at `author/{slug}` (or a redirect recorded from it)
//! wins over the archive at that address and no slug has to be reserved. A shadowed archive
//! serves none of its pages, nor its feed.
//!
//! **Who has one.** Every account has an author slug, but only an author with published posts
//! has an archive: an author with none is a 404 (as an empty period is), decided from the live
//! [`ContentIndex`]'s count before anything is read from the store. The slug is resolved in
//! the live [`AuthorDirectory`], so an unknown one costs no read either. The address shows the
//! author slug, made from the display name every byline shows — never the login name, nor
//! the email.
//!
//! The envelope ([`CachedAuthorArchive`]) is cached under its own subtree
//! ([`AUTHOR_ARCHIVE_CACHE_PREFIX`](crate::AUTHOR_ARCHIVE_CACHE_PREFIX)), blunt-evicted by any
//! post or user change and by the settings that move its pages (posts per page, feed items,
//! the toggle itself). The heading — the author's display name — composes live, so a rename
//! shows at once.

use super::*;
use crate::author_archive_cache_key;
use crate::content_index::ContentIndex;

/// The first segment of every author archive's path.
pub(crate) const AUTHOR_BASE: &str = "author";

/// The address of the archive of the author whose slug is `slug`, percent-encoded for sending:
/// `/author/{slug}`.
pub(crate) fn author_href(slug: &str) -> String {
    encode_path(&format!("/{AUTHOR_BASE}/{slug}"))
}

/// The address of the archive of the author `user` (`/author/<slug>`, percent-encoded for
/// sending), when there is one to link to: author archives are on, the author has an author
/// slug, and has published posts (an author with none is a 404). Read from the live tables
/// alone, so it does not look for content shadowing the address: content at
/// `/author/<slug>` is what that link then shows, as it is for anyone typing it.
pub fn author_archive_url(
    settings: &SiteSettings,
    authors: &AuthorDirectory,
    index: &ContentIndex,
    user: u64,
) -> Option<String> {
    if !settings.author_archives || index.posts_by_author(user) == 0 {
        return None;
    }
    authors.slug(user).map(author_href)
}

/// One page of one author's archive, as a path names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AuthorTarget {
    /// The author's `User` id.
    pub(crate) user: u64,
    /// The author slug the path names (decoded).
    pub(crate) slug: String,
    /// The 1-based page.
    pub(crate) page: usize,
}

impl AuthorTarget {
    /// The archive's own path key, no slashes around it: `author/{slug}`.
    pub(crate) fn base(&self) -> String {
        format!("{AUTHOR_BASE}/{}", self.slug)
    }
}

/// The author slug a trimmed path key names as `author/{slug}`, if it has that shape (one
/// segment after `author`).
pub(crate) fn slug_in(key: &str) -> Option<&str> {
    let slug = key.strip_prefix(AUTHOR_BASE)?.strip_prefix('/')?;
    (!slug.is_empty() && !slug.contains('/')).then_some(slug)
}

/// The author archive page a trimmed path key names: `author/{slug}` → page 1, and
/// `author/{slug}/page/2` → page 2. `None` when the key has neither shape, author archives are
/// off, or no account has that slug.
pub(crate) fn author_archive_target(
    settings: &SiteSettings,
    authors: &AuthorDirectory,
    key: &str,
) -> Option<AuthorTarget> {
    if !settings.author_archives {
        return None;
    }
    let (base, page) = match slug_in(key) {
        Some(_) => (key, 1),
        None => strip_page_suffix(key)?,
    };
    let slug = slug_in(base)?;
    Some(AuthorTarget {
        user: authors.by_slug(slug)?,
        slug: slug.to_owned(),
        page,
    })
}

/// Whether the author has published posts reaching `page`, from the live content index with
/// no store read: the gate in front of every author-archive build.
pub(crate) fn author_reaches_page(
    index: &ContentIndex,
    settings: &SiteSettings,
    user: u64,
    page: usize,
) -> bool {
    let offset = (settings.posts_per_page as usize).saturating_mul(page.saturating_sub(1));
    offset < index.posts_by_author(user)
}

/// Whether a published post or page at the archive's own path shadows it: content wins at
/// the exact path, and a shadowed archive serves none of its pages (its pager would lead back
/// to the content) nor its feed.
pub(crate) async fn author_shadowed(
    store: &Arc<dyn RhypeStore>,
    target: &AuthorTarget,
) -> Result<bool, CoreError> {
    Ok(resolve_published_entity(store, &target.base())
        .await?
        .is_some())
}

/// The author's published posts, newest first: the posts the content index says are theirs,
/// read by id, published ones kept. The index names them, so no scan of every post is needed.
pub(crate) async fn author_posts(
    store: &Arc<dyn RhypeStore>,
    index: &ContentIndex,
    user: u64,
) -> Result<Vec<Object>, CoreError> {
    let ids: Vec<ObjectId> = index
        .posts_of_author(user)
        .into_iter()
        .map(ObjectId)
        .collect();
    let mut posts: Vec<Object> = store
        .get_many(&TypeName::from(POST_TYPE), &ids)
        .await?
        .into_iter()
        .filter(is_published)
        .collect();
    sort_newest_first(&mut posts);
    Ok(posts)
}

/// Build one page of an author archive. `Ok(None)` when the author has no published posts at
/// all (a 404), or `page` lies past the last one.
pub(crate) async fn build_author_archive(
    store: &Arc<dyn RhypeStore>,
    custom: &dyn CustomBlockRenderer,
    index: &ContentIndex,
    settings: &SiteSettings,
    user: u64,
    page: usize,
) -> Result<Option<CachedAuthorArchive>, CoreError> {
    let limit = settings.posts_per_page as usize;
    let offset = limit.saturating_mul(page.saturating_sub(1));
    let published = author_posts(store, index, user).await?;
    let total = published.len();
    if total == 0 || offset >= total {
        return Ok(None);
    }
    let page_slice: Vec<Object> = published.into_iter().skip(offset).take(limit).collect();
    let links = batch_row_links(store, &page_slice).await?;
    Ok(Some(CachedAuthorArchive {
        user_id: user,
        rows: to_cached_home_posts(store, &page_slice, &links, custom, Bake::of(settings)).await?,
        total,
        page,
    }))
}

/// Whether an author archive serves the trimmed path key `key` (an archive's path, or one of
/// its pages, `{archive}/page/N`, `page/1` included): author archives are on, the slug is an
/// author's, they have published posts reaching that page, and no published post or page
/// lives at `key` or at the archive's path. The HTTP layer asks this before its `/page/1` →
/// base redirect claims `{archive}/page/1`.
pub async fn is_author_archive(
    store: &Arc<dyn RhypeStore>,
    index: &ContentIndex,
    authors: &AuthorDirectory,
    settings: &SiteSettings,
    key: &str,
) -> Result<bool, CoreError> {
    let key = key.strip_suffix("/page/1").unwrap_or(key);
    let Some(target) = author_archive_target(settings, authors, key) else {
        return Ok(false);
    };
    if !author_reaches_page(index, settings, target.user, target.page) {
        return Ok(false);
    }
    Ok(resolve_published_entity(store, key).await?.is_none()
        && !author_shadowed(store, &target).await?)
}

/// Compose an author archive's page around its live heading.
pub(super) async fn compose_author_archive(
    theme: &ThemeEngine,
    chrome: &Chrome<'_>,
    slug: &str,
    archive: &CachedAuthorArchive,
) -> Result<String, ResolveError> {
    let base_href = format!("/{AUTHOR_BASE}/{slug}");
    let heading = ArchiveCtx {
        kind: ArchiveKind::Author,
        // An author with no display name has no byline; their archive is headed by the slug.
        name: chrome
            .authors
            .name(archive.user_id)
            .unwrap_or(slug)
            .to_owned(),
        description: None,
        total: archive.total,
        taxonomy: None,
        hierarchical: false,
        period: None,
        feed: Some(ArchiveFeedCtx::under(&base_href)),
    };
    compose_listing(
        theme,
        chrome,
        heading,
        Some(base_href),
        archive.page,
        &archive.rows,
    )
    .await
}

/// The gates every author-archive page passes before it is built or read from the cache: the
/// author has posts reaching the page, and no content shadows the archive. `Some` is the
/// answer when a gate fails.
async fn gate(
    store: &Arc<dyn RhypeStore>,
    chrome: &Chrome<'_>,
    target: &AuthorTarget,
) -> Option<Resolved> {
    if !author_reaches_page(chrome.index, chrome.settings, target.user, target.page) {
        return Some(Resolved::NotFound);
    }
    match author_shadowed(store, target).await {
        Ok(false) => None,
        Ok(true) => Some(Resolved::NotFound),
        Err(e) => Some(Resolved::Error(e.into())),
    }
}

/// Cache-first resolution of one author-archive page, the author twin of `serve_date_archive`:
/// a hit (whose baked author and page match) composes with no store read; a miss builds,
/// writes through and composes. An author with no published posts, or an out-of-range page,
/// is a 404 that is never cached.
pub(super) async fn serve_author_archive(
    store: &Arc<dyn RhypeStore>,
    cache: &RenderTicket,
    theme: &ThemeEngine,
    custom: &dyn CustomBlockRenderer,
    chrome: &Chrome<'_>,
    target: &AuthorTarget,
) -> Resolved {
    if let Some(answer) = gate(store, chrome, target).await {
        return answer;
    }
    let (slug, page) = (target.slug.as_str(), target.page);
    let key = author_archive_cache_key(slug, page);
    match cache.get(&key).await {
        Ok(bytes) => match serde_json::from_slice::<CachedAuthorArchive>(&bytes) {
            Ok(archive) if archive.user_id == target.user && archive.page == page => {
                return found(compose_author_archive(theme, chrome, slug, &archive).await);
            }
            Ok(_) => {
                tracing::warn!(%slug, page, "author-archive cache entry is for another author or page; rebuilding");
            }
            Err(e) => {
                tracing::warn!(%slug, page, error = %e, "author-archive cache entry not in the current format; re-rendering");
            }
        },
        Err(CoreError::NotFound { .. }) => {}
        Err(e) => {
            tracing::warn!(%slug, page, error = %e, "author-archive cache read failed; falling back to render");
        }
    }

    let built = build_author_archive(
        store,
        custom,
        chrome.index,
        chrome.settings,
        target.user,
        page,
    )
    .await;
    match built {
        Ok(Some(archive)) => {
            match serde_json::to_vec(&archive) {
                Ok(bytes) => {
                    if let Err(e) = cache.fill(&key, bytes).await {
                        tracing::warn!(%slug, page, error = %e, "author-archive cache write-through failed; serving uncached render");
                    }
                }
                Err(e) => {
                    tracing::warn!(%slug, page, error = %e, "could not serialize the author-archive envelope; serving uncached render");
                }
            }
            found(compose_author_archive(theme, chrome, slug, &archive).await)
        }
        Ok(None) => Resolved::NotFound,
        Err(e) => Resolved::Error(e.into()),
    }
}

/// Resolve one author-archive page uncached — the `resolve_path` twin of
/// [`serve_author_archive`].
pub(super) async fn resolve_author_archive(
    store: &Arc<dyn RhypeStore>,
    theme: &ThemeEngine,
    custom: &dyn CustomBlockRenderer,
    chrome: &Chrome<'_>,
    target: &AuthorTarget,
) -> Resolved {
    if let Some(answer) = gate(store, chrome, target).await {
        return answer;
    }
    let built = build_author_archive(
        store,
        custom,
        chrome.index,
        chrome.settings,
        target.user,
        target.page,
    )
    .await;
    match built {
        Ok(Some(archive)) => {
            found(compose_author_archive(theme, chrome, &target.slug, &archive).await)
        }
        Ok(None) => Resolved::NotFound,
        Err(e) => Resolved::Error(e.into()),
    }
}

fn found(composed: Result<String, ResolveError>) -> Resolved {
    match composed {
        Ok(html) => Resolved::Found(html),
        Err(e) => Resolved::Error(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings(on: bool) -> SiteSettings {
        SiteSettings {
            author_archives: on,
            ..SiteSettings::default()
        }
    }

    fn dir() -> AuthorDirectory {
        AuthorDirectory::from_rows([(7, "Ada".to_owned(), "ada".to_owned())])
    }

    #[test]
    fn only_an_authors_slug_under_author_is_a_target() {
        let target = |key: &str| author_archive_target(&settings(true), &dir(), key);
        let ada = |page| {
            Some(AuthorTarget {
                user: 7,
                slug: "ada".to_owned(),
                page,
            })
        };
        assert_eq!(target("author/ada"), ada(1));
        assert_eq!(target("author/ada/page/3"), ada(3));
        for not_one in [
            "author",
            "author/",
            "author/nobody",
            "author/ada/feed",
            "author/ada/x",
            "author/ada/page/1x",
            "authors/ada",
            "ada",
        ] {
            assert_eq!(target(not_one), None, "{not_one:?}");
        }
        assert_eq!(
            author_archive_target(&settings(false), &dir(), "author/ada"),
            None,
            "switched off"
        );
    }

    #[test]
    fn hrefs_are_encoded_once() {
        assert_eq!(author_href("ada"), "/author/ada");
        assert_eq!(author_href("zoë"), "/author/zo%C3%AB");
    }
}
