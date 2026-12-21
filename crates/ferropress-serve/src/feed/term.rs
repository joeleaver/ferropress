//! A term archive's own feed: `{archive}/feed` (RSS 2.0) and `{archive}/feed/atom` (Atom 1.0),
//! listing the newest `reading.feed_items` published posts of the archive — the term and every
//! descendant, rolled up exactly as the archive page lists them.
//!
//! `feed` is a reserved term slug at every level, so `{archive}/feed` can never be another
//! term's archive. The envelope is cached inside the archive's own cache subtree
//! (`prerender/listing/term/{chain}/feed.json`), so every eviction that drops the term
//! archives (any post or term change, the feed and pagination settings) drops their feeds too.

use super::*;

use crate::TERM_ARCHIVE_CACHE_PREFIX;
use crate::taxonomies::TaxonomySet;

/// The cached term feed: the term it was built for (checked against the path that read it, as
/// the archive pages do) and its items.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CachedTermFeed {
    pub term_id: u64,
    pub items: Vec<CachedFeedItem>,
}

/// The cache key of the feed of the term archive at `term_path` (its trimmed chain).
fn term_feed_cache_key(term_path: &str) -> BlobKey {
    BlobKey(format!("{TERM_ARCHIVE_CACHE_PREFIX}/{term_path}/feed.json"))
}

/// Serve the feed of the term archive at `term_path` (the trimmed chain
/// [`TaxonomySet::resolve_archive_path`] resolved to `term_id`), cache-first. The channel is
/// the term's: its name before the site title, its description (else the site's tagline, else
/// the title), and its archive page as the alternate link.
#[allow(clippy::too_many_arguments)]
pub async fn serve_term_feed(
    store: &Arc<dyn RhypeStore>,
    cache: &RenderTicket,
    custom: &dyn CustomBlockRenderer,
    settings: &SiteSettings,
    authors: &AuthorDirectory,
    index: &ContentIndex,
    taxonomies: &TaxonomySet,
    term_id: u64,
    term_path: &str,
    format: FeedFormat,
    request_origin: Option<&str>,
) -> Result<String, CoreError> {
    let key = term_feed_cache_key(term_path);
    let feed = match read_cached::<CachedTermFeed>(cache, &key, "term").await {
        Some(feed) if feed.term_id == term_id => feed,
        _ => {
            let (objects, links, _total) = content::rollup_published_posts(
                store,
                taxonomies,
                term_id,
                0,
                settings.feed_items as usize,
            )
            .await?;
            let built = CachedTermFeed {
                term_id,
                items: items_from_posts(
                    &objects,
                    &links.authors,
                    custom,
                    content::typography(settings),
                ),
            };
            write_through(cache, &key, &built, "term").await;
            built
        }
    };

    let base = resolve_base(settings, request_origin);
    // `term_path` is the decoded chain the request resolved; every URL below is sent encoded.
    let archive_href = ferropress_core::encode_path(&format!("/{term_path}"));
    let self_path = |format: FeedFormat| match format {
        FeedFormat::Rss => format!("{archive_href}/feed"),
        FeedFormat::Atom => format!("{archive_href}/feed/atom"),
    };
    let site_title = settings.title_or_default();
    let term = taxonomies.term(term_id);
    let name = term.map(|t| t.name.as_str()).unwrap_or_default();
    let description = term
        .map(|t| t.description.trim())
        .filter(|d| !d.is_empty())
        .or_else(|| Some(settings.tagline.trim()).filter(|t| !t.is_empty()))
        .unwrap_or(site_title);
    let channel = Channel {
        title: if name.trim().is_empty() {
            site_title.to_owned()
        } else {
            format!("{name} — {site_title}")
        },
        description: description.to_owned(),
        link: abs_url(&base, &archive_href),
        self_link: abs_url(&base, &self_path(format)),
        id: feed_identity_at(settings, &self_path(FeedFormat::Atom)),
        author: site_title.to_owned(),
        updated: items_updated_millis(&feed.items),
    };
    let entries = post_entries(&feed.items, settings, authors, index, &base);
    Ok(match format {
        FeedFormat::Rss => doc::rss(&channel, &entries),
        FeedFormat::Atom => doc::atom(&channel, &entries),
    })
}
