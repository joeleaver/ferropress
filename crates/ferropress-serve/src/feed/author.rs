//! An author archive's own feed: `/author/{slug}/feed` (RSS 2.0) and `/author/{slug}/feed/atom`
//! (Atom 1.0), listing the newest `reading.feed_items` published posts of that author — the
//! posts the archive page lists.
//!
//! Ranked as the archive is (`content::author_archive`, *Precedence*): after the redirect table
//! and content, so the HTTP layer asks for it only once neither answers, and it is not served
//! while content lives at the archive's path. The envelope is cached inside the author-archive
//! subtree (`prerender/listing/author/{slug}/feed.json`), so every eviction that drops the
//! archives (any post or user change, the feed and pagination settings, the toggle) drops their
//! feeds too.

use super::*;

use crate::author_feed_cache_key;
use crate::content::{AuthorTarget, author_archive_target, author_href, author_reaches_page};
use crate::content_index::ContentIndex;

/// The feed of one author's archive, as a path names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthorFeedRoute {
    target: AuthorTarget,
    format: FeedFormat,
}

/// The cached author feed: the author it was built for (checked against the user the slug
/// resolves to now, as the archive pages are) and its items.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CachedAuthorFeed {
    pub user_id: u64,
    pub items: Vec<CachedFeedItem>,
}

/// The author feed `path` names, when its archive is live: author archives are on, the slug
/// is an author's, and they have published posts. A trailing slash is accepted. Whether content
/// shadows it is the store's to answer, in [`serve_author_feed`].
pub fn author_feed_route(
    settings: &SiteSettings,
    authors: &AuthorDirectory,
    index: &ContentIndex,
    path: &str,
) -> Option<AuthorFeedRoute> {
    let key = content::slug_from_path(path);
    let (base, format) = match key.strip_suffix("/feed/atom") {
        Some(base) => (base, FeedFormat::Atom),
        None => (key.strip_suffix("/feed")?, FeedFormat::Rss),
    };
    let target = author_archive_target(settings, authors, base)?;
    if target.page != 1 || !author_reaches_page(index, settings, target.user, 1) {
        return None;
    }
    Some(AuthorFeedRoute { target, format })
}

impl AuthorFeedRoute {
    /// The format asked for.
    pub fn format(&self) -> FeedFormat {
        self.format
    }
}

/// Serve the feed `route` names, cache-first. `Ok(None)` when a published post or page lives at
/// the archive's path or at the feed's own (content wins, and the caller goes on to serve it).
/// The channel is the author's: their name before the site title, the site's tagline (else the
/// title), and their archive page as the alternate link.
#[allow(clippy::too_many_arguments)]
pub async fn serve_author_feed(
    store: &Arc<dyn RhypeStore>,
    cache: &RenderTicket,
    custom: &dyn CustomBlockRenderer,
    settings: &SiteSettings,
    authors: &AuthorDirectory,
    index: &ContentIndex,
    route: &AuthorFeedRoute,
    request_origin: Option<&str>,
) -> Result<Option<String>, CoreError> {
    let target = &route.target;
    let feed_key = match route.format {
        FeedFormat::Rss => format!("{}/feed", target.base()),
        FeedFormat::Atom => format!("{}/feed/atom", target.base()),
    };
    if content::author_shadowed(store, target).await?
        || content::resolve_published_entity(store, &feed_key)
            .await?
            .is_some()
    {
        return Ok(None);
    }

    let key = author_feed_cache_key(&target.slug);
    let feed = match read_cached::<CachedAuthorFeed>(cache, &key, "author").await {
        Some(feed) if feed.user_id == target.user => feed,
        _ => {
            let mut posts = content::author_posts(store, index, target.user).await?;
            posts.truncate(settings.feed_items as usize);
            let ids: Vec<_> = posts.iter().map(|p| p.id).collect();
            let post_type = ferropress_core::value::TypeName::from(ferropress_core::POST_TYPE);
            let links = store.get_links_many(&post_type, &ids, "author").await?;
            let built = CachedAuthorFeed {
                user_id: target.user,
                items: items_from_posts(&posts, &links, custom, content::typography(settings)),
            };
            write_through(cache, &key, &built, "author").await;
            built
        }
    };

    let base = resolve_base(settings, request_origin);
    let archive_href = author_href(&target.slug);
    let self_path = |format: FeedFormat| match format {
        FeedFormat::Rss => format!("{archive_href}/feed"),
        FeedFormat::Atom => format!("{archive_href}/feed/atom"),
    };
    let site_title = settings.title_or_default();
    let name = authors.name(target.user).unwrap_or(&target.slug);
    let description = Some(settings.tagline.trim())
        .filter(|t| !t.is_empty())
        .unwrap_or(site_title);
    let channel = Channel {
        title: format!("{name} — {site_title}"),
        description: description.to_owned(),
        link: abs_url(&base, &archive_href),
        self_link: abs_url(&base, &self_path(route.format)),
        id: feed_identity_at(settings, &self_path(FeedFormat::Atom)),
        author: name.to_owned(),
        updated: items_updated_millis(&feed.items),
    };
    let entries = post_entries(&feed.items, authors, &base, content::typography(settings));
    Ok(Some(match route.format {
        FeedFormat::Rss => doc::rss(&channel, &entries),
        FeedFormat::Atom => doc::atom(&channel, &entries),
    }))
}
