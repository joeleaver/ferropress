//! The site's comments feed: `/comments/feed` (RSS 2.0) and `/comments/feed/atom` (Atom 1.0),
//! the newest `reading.feed_items` approved comments on published posts and pages — the same
//! comments the Recent Comments widget lists ([`crate::recent_comments`]).
//!
//! Cached like the site feed ([`comments_feed_cache_key`]) and evicted by the regen loop on any
//! comment, post or page change (a comment's target title and href are baked, and a target
//! unpublished takes its comments out) and on `reading.feed_items`. The commenter's display
//! name is resolved live, like a post byline.

use super::*;

use ferropress_core::PAGE_TYPE;
use ferropress_core::value::Object;

use crate::content::escape_html;
use crate::content_index::ContentIndex;
use crate::recent_comments::recent_approved_comments;

/// The root-relative paths of the comments feed.
pub(crate) const COMMENTS_FEED_RSS_PATH: &str = "/comments/feed";
pub(crate) const COMMENTS_FEED_ATOM_PATH: &str = "/comments/feed/atom";

/// The cached comments feed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CachedCommentFeed {
    pub items: Vec<CachedCommentItem>,
}

/// One cached comment.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CachedCommentItem {
    /// The comment's object id (its feed identity).
    pub id: u64,
    /// The title of the post or page it was left on, and its own href (the static front page
    /// is linked at `/` instead, decided at compose time).
    pub target_title: String,
    pub target_href: String,
    /// Which one it is: its id, and whether that is a page's.
    pub target_id: u64,
    pub target_is_page: bool,
    /// The registered commenter, resolved to a name at compose time.
    pub user_id: Option<u64>,
    /// The guest commenter's name (used when there is no registered user).
    pub guest_name: String,
    /// The comment's plain text.
    pub body: String,
    pub created_at: Option<i64>,
}

/// The cache key of the comments feed (one envelope, both formats).
pub(crate) fn comments_feed_cache_key() -> BlobKey {
    BlobKey(format!(
        "{}/listing/comments-feed.json",
        crate::CACHE_PREFIX
    ))
}

async fn build_comments_feed(
    store: &Arc<dyn RhypeStore>,
    index: &ContentIndex,
    settings: &SiteSettings,
) -> Result<CachedCommentFeed, CoreError> {
    let recent = recent_approved_comments(store, index, settings.feed_items as usize).await?;
    let items = recent
        .into_iter()
        .map(|c| CachedCommentItem {
            id: c.comment.id.0,
            body: comment_body(&c.comment),
            target_title: c.target.title,
            target_href: c.target.href,
            target_id: c.target_id,
            target_is_page: c.target_type == PAGE_TYPE,
            user_id: c.user_id,
            guest_name: content::str_field(&c.comment, "author_name"),
            created_at: c.comment.get("created_at").and_then(Value::as_datetime),
        })
        .collect();
    Ok(CachedCommentFeed { items })
}

/// Serve the comments feed in `format`, cache-first.
#[allow(clippy::too_many_arguments)]
pub async fn serve_comments_feed(
    store: &Arc<dyn RhypeStore>,
    cache: &RenderTicket,
    index: &ContentIndex,
    settings: &SiteSettings,
    authors: &AuthorDirectory,
    format: FeedFormat,
    request_origin: Option<&str>,
) -> Result<String, CoreError> {
    let key = comments_feed_cache_key();
    let feed = match read_cached::<CachedCommentFeed>(cache, &key, "comments").await {
        Some(feed) => feed,
        None => {
            let built = build_comments_feed(store, index, settings).await?;
            write_through(cache, &key, &built, "comments").await;
            built
        }
    };

    let base = resolve_base(settings, request_origin);
    let site_title = settings.title_or_default();
    let self_path = match format {
        FeedFormat::Rss => COMMENTS_FEED_RSS_PATH,
        FeedFormat::Atom => COMMENTS_FEED_ATOM_PATH,
    };
    let channel = Channel {
        title: format!("Comments on {site_title}"),
        description: format!("The latest comments on {site_title}"),
        link: if base.is_empty() {
            "/".to_owned()
        } else {
            base.clone()
        },
        self_link: abs_url(&base, self_path),
        id: feed_identity_at(settings, COMMENTS_FEED_ATOM_PATH),
        author: site_title.to_owned(),
        updated: feed
            .items
            .iter()
            .filter_map(|i| i.created_at)
            .max()
            .unwrap_or(0),
    };
    let entries: Vec<Entry> = feed
        .items
        .iter()
        .map(|item| {
            let author = commenter_name(authors, item.user_id, &item.guest_name);
            let on_front = item.target_is_page && settings.front_page_id == Some(item.target_id);
            let target_href = if on_front { "/" } else { &item.target_href };
            Entry {
                title: format!(
                    "Comment on {} by {author}",
                    content::title_or_placeholder(&item.target_title)
                ),
                link: abs_url(
                    &base,
                    &format!("{}#fp-comments", ferropress_core::encode_path(target_href)),
                ),
                // Stable and absolute, and independent of the target's (renameable) URL.
                id: format!(
                    "{}#comment-{}",
                    feed_identity_at(settings, COMMENTS_FEED_ATOM_PATH),
                    item.id
                ),
                id_is_permalink: false,
                published: item.created_at,
                updated: item.created_at,
                author: Some(author),
                summary: String::new(),
                content: comment_html(&item.body),
            }
        })
        .collect();
    Ok(match format {
        FeedFormat::Rss => doc::rss(&channel, &entries),
        FeedFormat::Atom => doc::atom(&channel, &entries),
    })
}

/// A comment's text: its `body`, else its derived `plaintext`.
pub(super) fn comment_body(comment: &Object) -> String {
    Some(content::str_field(comment, "body"))
        .filter(|b| !b.trim().is_empty())
        .unwrap_or_else(|| content::str_field(comment, "plaintext"))
}

/// The name a comment is shown under: its registered author's display name (live), else the
/// guest name it was left with, else "Anonymous".
pub(super) fn commenter_name(
    authors: &AuthorDirectory,
    user_id: Option<u64>,
    guest_name: &str,
) -> String {
    user_id
        .and_then(|id| authors.name(id))
        .map(str::to_owned)
        .or_else(|| Some(guest_name.to_owned()).filter(|n| !n.trim().is_empty()))
        .unwrap_or_else(|| "Anonymous".to_owned())
}

/// A plain-text comment as HTML: escaped, a paragraph per blank-line-separated block, line
/// breaks kept.
pub(super) fn comment_html(body: &str) -> String {
    body.split("\n\n")
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .map(|p| format!("<p>{}</p>", escape_html(p).replace('\n', "<br>")))
        .collect()
}
