//! One post's or page's comments feed: `<permalink>/feed` (RSS 2.0) and
//! `<permalink>/feed/atom` (Atom 1.0), its newest `reading.feed_items` approved comments,
//! replies included, newest first — the feed WordPress serves at `<post path>/feed/` for every
//! post and page.
//!
//! **Which entries have one.** Only a published post or page, resolved live from the store
//! ([`crate::resolve_published_entity`], the same rule the page and the comments island use),
//! so a draft, private, scheduled, trashed or deleted entry's feed is a 404 the moment the
//! store says so. Closing an entry's comments keeps its feed: the comments already there are
//! still public, as on the page.
//!
//! **What is cached.** Only the comments, in one envelope per entry, keyed by the entry's type
//! and id ([`entry_comments_feed_cache_key`]) so a slug change or a re-parented page needs no
//! eviction. Everything the entry itself says (its title, its address) and the commenter's
//! display name are composed live. The regen loop evicts the envelope when one of the entry's
//! comments changes (a new one, an approval, an unapproval, an edit, a delete), when the entry
//! is deleted, and on `reading.feed_items`; no other cached page or feed is touched.

use super::*;

use ferropress_core::query::Edge;
use ferropress_core::value::{Object, ObjectId, TypeName};
use ferropress_core::{COMMENT_TYPE, CommentStatus, PAGE_TYPE};

use super::comments::{COMMENTS_FEED_ATOM_PATH, comment_body, comment_html, commenter_name};
use crate::ENTRY_COMMENTS_FEED_CACHE_PREFIX;
use crate::comment_counts::Entry as FeedEntry;

/// The inverse relation on a post or page listing its comments.
const COMMENTS_FIELD: &str = "comments";
/// A comment's registered author.
const AUTHOR_FIELD: &str = "author";

/// The cached comments of one entry.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CachedEntryComments {
    /// The entry they belong to, checked against the entry that read them.
    pub entry: FeedEntry,
    /// Newest first, at most `reading.feed_items`.
    pub items: Vec<CachedEntryComment>,
}

/// One cached comment.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CachedEntryComment {
    /// The comment's object id (its feed identity).
    pub id: u64,
    /// The registered commenter, resolved to a name at compose time.
    pub user_id: Option<u64>,
    /// The guest commenter's name (used when there is no registered user).
    pub guest_name: String,
    /// The comment's plain text.
    pub body: String,
    pub created_at: Option<i64>,
}

/// The cache key of `entry`'s comments feed (one envelope, both formats).
pub(crate) fn entry_comments_feed_cache_key(entry: FeedEntry) -> BlobKey {
    let name = match entry {
        FeedEntry::Post(id) => format!("post-{id}"),
        FeedEntry::Page(id) => format!("page-{id}"),
    };
    BlobKey(format!("{ENTRY_COMMENTS_FEED_CACHE_PREFIX}/{name}.json"))
}

/// The entry path and format a comments-feed `path` names: `<entry>/feed` (RSS) or
/// `<entry>/feed/atom`, a trailing slash allowed, with the entry path trimmed as
/// [`content::slug_from_path`] keys it. `None` for any other path, and for a bare `/feed`
/// (the site root's feed is not an entry's).
pub fn entry_feed_path(path: &str) -> Option<(&str, FeedFormat)> {
    let key = content::slug_from_path(path);
    let (base, format) = match key.strip_suffix("/feed/atom") {
        Some(base) => (base, FeedFormat::Atom),
        None => (key.strip_suffix("/feed")?, FeedFormat::Rss),
    };
    (!base.is_empty()).then_some((base, format))
}

/// The newest `limit` approved comments on `entry_type` object `entry_id`, newest first.
/// Approved-ness is filtered before the cap, so pending spam can never crowd real comments
/// out.
async fn build_entry_comments(
    store: &Arc<dyn RhypeStore>,
    entry_type: &str,
    entry_id: ObjectId,
    entry: FeedEntry,
    limit: usize,
) -> Result<CachedEntryComments, CoreError> {
    let links = store
        .get_links(&Edge {
            type_name: TypeName::from(entry_type),
            id: entry_id,
            field: COMMENTS_FIELD.to_owned(),
        })
        .await?;
    let ids: Vec<ObjectId> = links.into_iter().map(|(id, _)| id).collect();
    let comment_type = TypeName::from(COMMENT_TYPE);
    let mut approved: Vec<Object> = if ids.is_empty() {
        Vec::new()
    } else {
        store.get_many(&comment_type, &ids).await?
    };
    approved.retain(|c| content::str_field(c, "status") == CommentStatus::Approved.as_str());
    let key = |o: &Object| {
        (
            o.get("created_at")
                .and_then(Value::as_datetime)
                .unwrap_or(i64::MIN),
            o.id,
        )
    };
    approved.sort_by_key(|o| std::cmp::Reverse(key(o)));
    approved.truncate(limit);

    let ids: Vec<ObjectId> = approved.iter().map(|c| c.id).collect();
    let users = if ids.is_empty() {
        Vec::new()
    } else {
        store
            .get_links_many(&comment_type, &ids, AUTHOR_FIELD)
            .await?
    };
    let items = approved
        .iter()
        .zip(users)
        .map(|(c, user)| CachedEntryComment {
            id: c.id.0,
            user_id: user.first().map(|id| id.0),
            guest_name: content::str_field(c, "author_name"),
            body: comment_body(c),
            created_at: c.get("created_at").and_then(Value::as_datetime),
        })
        .collect();
    Ok(CachedEntryComments { entry, items })
}

/// Serve the comments feed of the published `entry_type` object `entry` (as
/// [`crate::resolve_published_entity`] returned it) in `format`, cache-first.
///
/// The channel follows WordPress's: "Comments on: {title}", the entry's page as its link, and
/// each item titled "By: {commenter}". An item's id is the comment's id in the site comments
/// feed, so a reader following both sees one comment once.
#[allow(clippy::too_many_arguments)]
pub async fn serve_entry_comments_feed(
    store: &Arc<dyn RhypeStore>,
    cache: &RenderTicket,
    settings: &SiteSettings,
    authors: &AuthorDirectory,
    entry_type: &str,
    entry: &Object,
    format: FeedFormat,
    request_origin: Option<&str>,
) -> Result<String, CoreError> {
    let which = FeedEntry::of(entry_type, entry.id.0)
        .ok_or_else(|| CoreError::Store(format!("{entry_type} entries have no comments feed")))?;
    let path = crate::object_output_path(entry_type, entry)
        .ok_or_else(|| CoreError::Store(format!("{entry_type} {} has no permalink", entry.id.0)))?;
    let key = entry_comments_feed_cache_key(which);
    let cached = read_cached::<CachedEntryComments>(cache, &key, "entry comments")
        .await
        .filter(|cached| cached.entry == which);
    let feed = match cached {
        Some(feed) => feed,
        None => {
            let limit = settings.feed_items as usize;
            let built = build_entry_comments(store, entry_type, entry.id, which, limit).await?;
            write_through(cache, &key, &built, "entry comments").await;
            built
        }
    };

    let base = resolve_base(settings, request_origin);
    let href = format!("/{path}");
    // The static front page's own address is `/`.
    let page_href = if entry_type == PAGE_TYPE && settings.front_page_id == Some(entry.id.0) {
        "/".to_owned()
    } else {
        href.clone()
    };
    let atom_path = format!("{href}/feed/atom");
    let self_path = match format {
        FeedFormat::Rss => format!("{href}/feed"),
        FeedFormat::Atom => atom_path.clone(),
    };
    let title = content::title_or_placeholder(&content::str_field(entry, "title")).to_owned();
    let entry_updated = || {
        ["updated_at", "published_at"]
            .iter()
            .find_map(|field| entry.get(field).and_then(Value::as_datetime))
    };
    let channel = Channel {
        title: format!("Comments on: {title}"),
        description: format!("The latest comments on {title}"),
        link: abs_url(&base, &ferropress_core::encode_path(&page_href)),
        self_link: abs_url(&base, &ferropress_core::encode_path(&self_path)),
        id: feed_identity_at(settings, &ferropress_core::encode_path(&atom_path)),
        author: settings.title_or_default().to_owned(),
        // An entry with no comments yet was last changed when the entry was.
        updated: feed
            .items
            .iter()
            .filter_map(|i| i.created_at)
            .max()
            .or_else(entry_updated)
            .unwrap_or(0),
    };
    let comments_link = abs_url(
        &base,
        &format!("{}#fp-comments", ferropress_core::encode_path(&page_href)),
    );
    let entries: Vec<Entry> = feed
        .items
        .iter()
        .map(|item| {
            let author = commenter_name(authors, item.user_id, &item.guest_name);
            Entry {
                title: format!("By: {author}"),
                link: comments_link.clone(),
                // The same id the site comments feed gives this comment.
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
