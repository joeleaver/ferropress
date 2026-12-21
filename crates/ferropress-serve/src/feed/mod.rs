//! Syndication feeds (RSS 2.0 + Atom 1.0) as a **cached listing page**.
//!
//! The feed is the second consumer of the `prerender/listing/` cache namespace the
//! home-page slice reserved (the first was `/`). It follows the SAME discipline as
//! [`CachedFront`](crate::content): a **content-stable** envelope ([`CachedFeed`]) is cached
//! once (one blob, both formats), and everything site-configuration-dependent is composed
//! **live** at request time — so a `site.url` / `site.title` / `site.tagline` edit or an author
//! rename is reflected on the next request with **no feed regeneration**. The change-driven
//! regen loop only ever **evicts** the feed (see [`ServeEngine`](crate::ServeEngine)); this
//! read path ([`serve_feed`]) is the sole populator.
//!
//! ## What is cached vs composed live
//!
//! Cached (in [`CachedFeedItem`]): the post's title, slug, uuid, excerpt, the rendered +
//! media-rewritten HTML body, and the raw `published_at` / `updated_at` millis + `author_id`.
//! Composed **live** in [`compose_rss`] / [`compose_atom`]: the channel/feed metadata (title,
//! description, links) from the current [`SiteSettings`]; the RFC-822 / RFC-3339 date strings;
//! the byline NAME resolved from the [`AuthorDirectory`]; and — crucially — the ABSOLUTE form
//! of every URL. The cached body carries the same site-relative `src="/media/{uuid}"` /
//! `href="/slug"` a permalink caches; because a feed is fetched off-origin (a reader has no base
//! URI to resolve a relative URL against), those are absolutized against the site base at
//! compose time ([`absolutize_root_relative`]) — LIVE, never baked, so the envelope stays
//! base-independent and a `site.url` change needs no eviction.
//!
//! ## The site base
//!
//! Absolute URLs need a base origin. It is resolved ([`resolve_base`](crate::site_url::resolve_base)) as `site.url` when set,
//! else the request's `{scheme}://{host}` (a standard CMS fallback so feeds work out of the box
//! before `site.url` is configured), else empty (a degraded relative-URL feed — the only case a
//! reader cannot navigate; documented). The Atom feed `<id>` deliberately does NOT use the
//! request-host fallback: identity must be stable, so it derives from `site.url` (or a fixed
//! absolute `tag:` URI) only.
//!
//! ## Security
//!
//! The feed bakes user-controlled title/excerpt (raw store scalars) and the rendered body into
//! XML. Every interpolation point — text nodes AND attribute values — goes through
//! [`xml_escape`](crate::site_url::xml_escape), a single-pass classifier that entity-escapes `& < > " '` and DROPS
//! XML-1.0-illegal characters (C0 controls except tab/LF/CR, and U+FFFE/U+FFFF), so a stray or
//! malicious character can never make the document ill-formed (one illegal char rejects the
//! whole feed for every subscriber). The body is entity-escaped as TEXT inside
//! `<content:encoded>` / `<content type="html">` (the defined semantics of those elements) —
//! never CDATA, sidestepping the `]]>` termination hazard. The only raw HTML in a body comes
//! from `BlockKind::Custom` (operator-installed, trusted plugins), the same accepted trust
//! boundary the on-site page already carries — now also reaching reader contexts.

use std::borrow::Cow;
use std::sync::Arc;

use ferropress_core::BlockTree;
use ferropress_core::error::CoreError;
use ferropress_core::ports::BlobKey;
use ferropress_core::store::RhypeStore;
use ferropress_core::value::Value;
use ferropress_render::{CustomBlockRenderer, RenderMode, Typography};
use ferropress_render_form::SiteSettings;
use serde::{Deserialize, Serialize};

use crate::authors::AuthorDirectory;
use crate::cache::RenderTicket;
use crate::content;
use crate::content_index::ContentIndex;
use crate::front_links::FrontLinks;
use crate::site_url::{abs_url, resolve_base};

use self::doc::{Channel, Entry};
use self::xml::absolutize_root_relative;

mod author;
mod comments;
mod doc;
mod entry;
mod term;
mod xml;

pub use self::author::{AuthorFeedRoute, author_feed_route, serve_author_feed};
pub(crate) use self::comments::comments_feed_cache_key;
pub use self::comments::serve_comments_feed;
pub(crate) use self::entry::entry_comments_feed_cache_key;
pub use self::entry::{entry_feed_path, serve_entry_comments_feed};
pub use self::term::serve_term_feed;

/// Which syndication format to serialize a [`CachedFeed`] into. Both share one cached envelope
/// and differ only in the compose step.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FeedFormat {
    /// RSS 2.0, served at `/feed.xml`.
    Rss,
    /// Atom 1.0 (RFC 4287), served at `/feed.atom`.
    Atom,
}

impl FeedFormat {
    /// The `Content-Type` (with charset) the HTTP handler must set for this format.
    pub fn content_type(self) -> &'static str {
        match self {
            FeedFormat::Rss => "application/rss+xml; charset=utf-8",
            FeedFormat::Atom => "application/atom+xml; charset=utf-8",
        }
    }

    /// The feed's own site-relative path — the target of its `rel="self"` link and the HTML
    /// autodiscovery `<link>`. Single-sourced so the route, the self-link, and the chrome can
    /// never drift.
    pub fn path(self) -> &'static str {
        match self {
            FeedFormat::Rss => "/feed.xml",
            FeedFormat::Atom => "/feed.atom",
        }
    }

    /// The path of the site's comments feed in this format.
    pub fn comments_path(self) -> &'static str {
        match self {
            FeedFormat::Rss => comments::COMMENTS_FEED_RSS_PATH,
            FeedFormat::Atom => comments::COMMENTS_FEED_ATOM_PATH,
        }
    }

    /// The path of the feed that sits below `href`: a post's or page's own comments feed, or
    /// a term or author archive's feed.
    pub fn below(self, href: &str) -> String {
        match self {
            FeedFormat::Rss => format!("{href}/feed"),
            FeedFormat::Atom => format!("{href}/feed/atom"),
        }
    }
}

/// The cached feed envelope: content-stable rows only. Stored (serialized as JSON) at
/// [`feed_cache_key`]. ONE envelope backs BOTH formats (RSS + Atom compose from the same rows,
/// so the two feeds can never disagree). Like [`CachedFront`](crate::content), it holds nothing
/// site-configuration-dependent — the chrome, dates, byline names, and absolute URLs are all
/// composed live. `#[serde(deny_unknown_fields)]` (on the envelope AND the row) makes format
/// drift fail-closed → the read path re-renders and self-heals on first access.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CachedFeed {
    /// The most-recent published posts, newest first (capped at `reading.feed_items`).
    pub items: Vec<CachedFeedItem>,
}

/// One content-stable feed row. The dateline is RFC-formatted, the byline NAME resolved, and
/// the body URLs absolutized LIVE at compose time — so only the raw millis + the author id +
/// the site-relative body are cached (a `site.url` edit or an author rename needs no feed
/// regeneration).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CachedFeedItem {
    /// The post title (`<title>`).
    pub title: String,
    /// The post slug — the permalink is `abs_url(base, "/{slug}")`, composed live.
    pub slug: String,
    /// The post's immutable public UUID — the stable, slug-independent guid / entry `<id>`
    /// (`urn:uuid:{uuid}`). Empty is tolerated: the guid/id falls back to the permalink.
    pub uuid: String,
    /// A short summary (`<description>` / `<summary>`).
    pub excerpt: String,
    /// The rendered, media-rewritten HTML body — carries site-RELATIVE `src`/`href` (absolutized
    /// live). Goes into `<content:encoded>` / `<content type="html">`, entity-escaped as text.
    pub content: String,
    /// [`BODY_FORMAT`](content::BODY_FORMAT) when [`Self::content`] was baked; any other value,
    /// or none, fails the envelope, which is rebuilt.
    #[serde(deserialize_with = "content::current_body_format")]
    pub body_format: u32,
    /// Publish instant (epoch millis, UTC) → RSS `<pubDate>` / Atom `<published>`. Optional: a
    /// CLI-seeded post carries no `published_at`.
    pub published_at: Option<i64>,
    /// Last-modified instant (epoch millis, UTC) → Atom `<updated>` (required; coalesced with
    /// `published_at`, then the epoch). Also the source of the feed-level `<updated>` /
    /// `<lastBuildDate>` (their max).
    pub updated_at: Option<i64>,
    /// The author's `User` id; the byline NAME is resolved live from the author directory.
    pub author_id: Option<u64>,
}

/// The reserved prerender-cache key for the feed envelope: `prerender/listing/feed.json`.
///
/// Deliberately a DEDICATED key, NOT `cache_key("/feed.xml")` (which would produce
/// `prerender/permalink/feed.xml.html` — the exact key a real Post slugged `feed.xml` also
/// produces, a silent two-way cache collision). It lives in the `listing/` namespace the
/// home-page slice reserved: no permalink slug can reach `listing/` (permalinks live one level
/// below, under `permalink/`), and `feed.json` never collides with the front page's
/// `listing/index.html`. The `.json` suffix marks it as an envelope, not final output.
pub(crate) fn feed_cache_key() -> BlobKey {
    BlobKey(format!("{}/listing/feed.json", crate::CACHE_PREFIX))
}

/// Build the [`CachedFeed`] envelope: the most-recent published posts (capped at
/// `settings.feed_items`), each with its rendered body.
///
/// Reuses [`content::recent_published_posts`] (the SAME scan/filter/sort/truncate + batched
/// author read the front-page galley uses, so the feed and galley can never drift on membership)
/// and renders each body through [`content::render_body`] (the one-shared-renderer path, so a
/// feed item's HTML is byte-identical to its permalink's). A row whose `block_tree` is
/// missing/non-Json/unparseable is logged and SKIPPED — never aborting the whole feed (the same
/// per-object tolerance the plugin-eviction scan uses).
///
/// `pub(crate)` so the read path ([`serve_feed`]) builds it on a miss. The regen loop never
/// calls this — it only *evicts* the feed.
pub(crate) async fn build_feed(
    store: &Arc<dyn RhypeStore>,
    custom: &dyn CustomBlockRenderer,
    settings: &SiteSettings,
) -> Result<CachedFeed, CoreError> {
    // The feed is not paginated (offset 0, always the newest `feed_items`) and does not (yet)
    // surface term chips — `recent_published_posts` also batches term links (for the
    // galley/single-page chip resolution) and a `total` (for the pager), both ignored here.
    let (objects, links, _total) =
        content::recent_published_posts(store, 0, settings.feed_items as usize).await?;
    Ok(CachedFeed {
        items: items_from_posts(
            &objects,
            &links.authors,
            custom,
            content::typography(settings),
        ),
    })
}

/// Project published posts (newest first) and their positionally aligned author links into
/// feed items — the one item-shaping rule the site feed and every term feed share. A post with
/// no block tree, or one that does not parse (logged), is skipped: there is nothing to syndicate.
/// Bodies are baked with `typography`; titles and excerpts stay as stored, for
/// [`post_entries`] to curl from the live setting.
pub(crate) fn items_from_posts(
    objects: &[ferropress_core::Object],
    authors: &[Vec<ferropress_core::value::ObjectId>],
    custom: &dyn CustomBlockRenderer,
    typography: Typography,
) -> Vec<CachedFeedItem> {
    let mut items = Vec::with_capacity(objects.len());
    for (obj, author_ids) in objects.iter().zip(authors.iter()) {
        let tree = match obj.get("block_tree") {
            Some(Value::Json(json)) => match BlockTree::from_json_value(json.clone()) {
                Ok(tree) => tree,
                Err(e) => {
                    tracing::warn!(
                        error = %e, object_id = obj.id.0,
                        "skipping a feed post whose block tree failed to parse",
                    );
                    continue;
                }
            },
            // No block tree at all -> nothing to syndicate for this row; skip.
            _ => continue,
        };
        items.push(CachedFeedItem {
            title: content::str_field(obj, "title"),
            slug: content::str_field(obj, "slug"),
            uuid: content::str_field(obj, "uuid"),
            excerpt: content::str_field(obj, "excerpt"),
            content: content::render_body(&tree, RenderMode::Publish, custom, typography),
            body_format: content::BODY_FORMAT,
            published_at: obj.get("published_at").and_then(Value::as_datetime),
            updated_at: obj.get("updated_at").and_then(Value::as_datetime),
            author_id: author_ids.first().map(|id| id.0),
        });
    }
    items
}

/// Cache-first resolution of the syndication feed — the static-first hot path, mirroring
/// [`serve_front`](crate::content) for `/`.
///
/// 1. Read the prerender cache ([`feed_cache_key`]). A hit deserializes the [`CachedFeed`] and
///    composes the requested `format` live (no store scan, no body re-render). A corrupt/legacy
///    entry that fails to deserialize is treated as a miss (self-heal).
/// 2. On a miss, [`build_feed`] the envelope, write it *through* to the cache, and compose.
///
/// Returns the composed XML for `format`. **Best-effort** cache: a blob read/write fault degrades
/// to a live build, never an error. The regen loop keeps the feed fresh by *evicting* it on a
/// reshaping change; this read path is the sole *populator*. Its write is versioned at the
/// `cache` ticket's tag, so a build that a reshaping change overtook can never replace the
/// eviction's tombstone (see [`PrerenderCache`](crate::PrerenderCache)).
///
/// `request_origin` is the request's `{scheme}://{host}` (from the HTTP handler), used as the
/// absolute-base fallback when `site.url` is unset. See [`resolve_base`].
#[allow(clippy::too_many_arguments)]
pub async fn serve_feed(
    store: &Arc<dyn RhypeStore>,
    cache: &RenderTicket,
    custom: &dyn CustomBlockRenderer,
    settings: &SiteSettings,
    authors: &AuthorDirectory,
    index: &ContentIndex,
    format: FeedFormat,
    request_origin: Option<&str>,
) -> Result<String, CoreError> {
    let key = feed_cache_key();

    let feed = match read_cached::<CachedFeed>(cache, &key, "site").await {
        Some(feed) => feed,
        None => {
            let built = build_feed(store, custom, settings).await?;
            write_through(cache, &key, &built, "site").await;
            built
        }
    };

    let base = resolve_base(settings, request_origin);
    Ok(match format {
        FeedFormat::Rss => compose_rss(settings, authors, index, &feed, &base),
        FeedFormat::Atom => compose_atom(settings, authors, index, &feed, &base),
    })
}

// ─── feed routes ──────────────────────────────────────────────────────────────────────────

/// A feed the page fallback answers (the site feeds have explicit routes of their own).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FeedRoute {
    /// `/comments/feed` (RSS) or `/comments/feed/atom`.
    Comments(FeedFormat),
    /// `{archive}/feed` (RSS) or `{archive}/feed/atom`: the feed of the live term archive
    /// `term_path` (its trimmed chain), which is term `term_id`.
    Term {
        term_id: u64,
        term_path: String,
        format: FeedFormat,
    },
}

/// The feed `path` names, if any. A trailing slash is accepted (`/comments/feed/` is the same
/// feed). A term feed is claimed only when its archive resolves live — `feed` is a reserved
/// term slug at every level, so no term archive can sit at a feed's own path.
pub fn feed_route(taxonomies: &crate::taxonomies::TaxonomySet, path: &str) -> Option<FeedRoute> {
    let key = content::slug_from_path(path);
    match key {
        "comments/feed" => return Some(FeedRoute::Comments(FeedFormat::Rss)),
        "comments/feed/atom" => return Some(FeedRoute::Comments(FeedFormat::Atom)),
        _ => {}
    }
    let (base, format) = match key.strip_suffix("/feed/atom") {
        Some(base) => (base, FeedFormat::Atom),
        None => (key.strip_suffix("/feed")?, FeedFormat::Rss),
    };
    let term_id = taxonomies.resolve_archive_path(base)?;
    Some(FeedRoute::Term {
        term_id,
        term_path: base.to_owned(),
        format,
    })
}

// ─── feed identity ────────────────────────────────────────────────────────────────────────

/// A stable, ABSOLUTE identity IRI for the Atom feed `<id>` (RFC 4287 §4.2.6 requires an
/// absolute IRI; a relative ref is invalid). Uses `site.url` when set (stable per origin); else a
/// fixed `tag:` URI (RFC 4151) — absolute and unchanging, so the feed identity survives before
/// `site.url` is configured (unlike the navigational base, identity must NOT follow the request
/// host, which would re-identify the feed per access host).
fn feed_identity(settings: &SiteSettings) -> String {
    feed_identity_at(settings, FeedFormat::Atom.path())
}

/// [`feed_identity`] for the Atom document at root-relative `atom_path` — every feed's
/// identity is its Atom URL on `site.url`, else the same fixed `tag:` URI scheme.
pub(super) fn feed_identity_at(settings: &SiteSettings, atom_path: &str) -> String {
    let site = settings.url.trim().trim_end_matches('/');
    if site.is_empty() {
        format!("tag:ferropress,2020:{atom_path}")
    } else {
        format!("{site}{atom_path}")
    }
}

/// Read a cached feed envelope at `key`: `None` on a miss, or on an entry not in the current
/// format (logged; the caller rebuilds and the cache self-heals).
pub(super) async fn read_cached<T: serde::de::DeserializeOwned>(
    cache: &RenderTicket,
    key: &BlobKey,
    what: &str,
) -> Option<T> {
    match cache.get(key).await {
        Ok(bytes) => match serde_json::from_slice::<T>(&bytes) {
            Ok(envelope) => Some(envelope),
            Err(e) => {
                tracing::warn!(feed = what, error = %e, "feed cache entry not in the current format; re-rendering");
                None
            }
        },
        Err(CoreError::NotFound { .. }) => None,
        Err(e) => {
            tracing::warn!(feed = what, error = %e, "feed cache read failed; falling back to a live build");
            None
        }
    }
}

/// Write a freshly built feed envelope through to the cache, best-effort (a failure is logged
/// and the uncached build is served).
pub(super) async fn write_through<T: Serialize>(
    cache: &RenderTicket,
    key: &BlobKey,
    envelope: &T,
    what: &str,
) {
    match serde_json::to_vec(envelope) {
        Ok(bytes) => {
            if let Err(e) = cache.fill(key, bytes).await {
                tracing::warn!(feed = what, error = %e, "feed cache write-through failed; serving uncached build");
            }
        }
        Err(e) => {
            tracing::warn!(feed = what, error = %e, "could not serialize the feed envelope for the cache; serving uncached build");
        }
    }
}

/// The feed-level modified instant = the max of each item's `updated_at` (coalesced with
/// `published_at`); the Unix epoch when the feed is empty. Content-derived and deterministic
/// (NOT request-time "now"), so two composes of the same cached envelope agree.
fn feed_updated_millis(feed: &CachedFeed) -> i64 {
    items_updated_millis(&feed.items)
}

/// [`feed_updated_millis`] over any list of post items.
fn items_updated_millis(items: &[CachedFeedItem]) -> i64 {
    items
        .iter()
        .filter_map(|i| i.updated_at.or(i.published_at))
        .max()
        .unwrap_or(0)
}

/// The stable id for an item, and whether it is itself a permalink (RSS `guid isPermaLink`).
///
///   * `urn:uuid:{uuid}` when the post carries its immutable uuid (the common case — permanent,
///     slug-independent, always absolute) → non-permalink.
///   * the absolute permalink when the uuid is somehow empty but a `base` is resolvable → a true
///     permalink.
///   * a stable absolute `tag:` URI when uuid AND base are both empty → non-permalink. A bare
///     relative `/slug` here would violate RFC 4287 §4.2.6 (atom:id MUST be an absolute IRI) and
///     would misrepresent an RSS guid as a resolvable permalink; the `tag:` fallback keeps the id
///     absolute in every configuration, mirroring [`feed_identity`].
///
/// Both fallbacks use the encoded path ([`item_path`]), since a permalink guid must resolve. A
/// uuid-less post with a non-ASCII slug therefore changed id once, when links began to be encoded.
fn item_id(item: &CachedFeedItem, base: &str) -> (String, bool) {
    if !item.uuid.trim().is_empty() {
        (format!("urn:uuid:{}", item.uuid), false)
    } else if base.is_empty() {
        (format!("tag:ferropress,2020:{}", item_path(item)), false)
    } else {
        (abs_url(base, &item_path(item)), true)
    }
}

/// A feed item's root-relative permalink: its decoded `/{slug}` percent-encoded once
/// ([`ferropress_core::encode_path`]), so a non-ASCII slug or one holding `?`, `#` or `%`
/// yields a URL (and an IRI) that leads back to the post.
fn item_path(item: &CachedFeedItem) -> String {
    ferropress_core::encode_path(&format!("/{}", item.slug))
}

/// The byline display name for a row, resolved LIVE from the author directory (`None` when the
/// post is author-less or the id is unknown — e.g. a since-deleted user).
fn author_name<'a>(item: &CachedFeedItem, authors: &'a AuthorDirectory) -> Option<&'a str> {
    item.author_id.and_then(|id| authors.name(id))
}

// ─── the site feed's documents ──────────────────────────────────────────────────────────

/// The site feed's channel, composed live from the current settings: the site's title and
/// tagline (the title again when there is no tagline, so the feed is never subtitle-less).
fn site_channel(
    settings: &SiteSettings,
    feed: &CachedFeed,
    base: &str,
    format: FeedFormat,
) -> Channel {
    let title = settings.title_or_default().to_owned();
    let description = if settings.tagline.trim().is_empty() {
        title.clone()
    } else {
        settings.tagline.clone()
    };
    Channel {
        author: title.clone(),
        title,
        description,
        link: if base.is_empty() {
            "/".to_owned()
        } else {
            base.to_owned()
        },
        self_link: abs_url(base, format.path()),
        id: feed_identity(settings),
        updated: feed_updated_millis(feed),
    }
}

/// A post feed's entries: each item's permalink, id and byline, composed live, its title and
/// summary shown with the site's typography, and its links to the static front page's own
/// address sent to the site's root ([`FrontLinks`]).
fn post_entries(
    items: &[CachedFeedItem],
    settings: &SiteSettings,
    authors: &AuthorDirectory,
    index: &ContentIndex,
    base: &str,
) -> Vec<Entry> {
    let typography = content::typography(settings);
    let front_links = FrontLinks::of(index, settings);
    items
        .iter()
        .map(|item| {
            let (id, id_is_permalink) = item_id(item, base);
            let body = match &front_links {
                Some(links) => links.rewrite(&item.content),
                None => Cow::Borrowed(item.content.as_str()),
            };
            Entry {
                title: typography.text(&item.title),
                link: abs_url(base, &item_path(item)),
                id,
                id_is_permalink,
                published: item.published_at,
                updated: item.updated_at,
                author: author_name(item, authors).map(str::to_owned),
                summary: typography.text(&item.excerpt),
                content: absolutize_root_relative(&body, base),
            }
        })
        .collect()
}

/// Compose the site's RSS 2.0 document from the cached envelope, live.
fn compose_rss(
    settings: &SiteSettings,
    authors: &AuthorDirectory,
    index: &ContentIndex,
    feed: &CachedFeed,
    base: &str,
) -> String {
    let channel = site_channel(settings, feed, base, FeedFormat::Rss);
    doc::rss(
        &channel,
        &post_entries(&feed.items, settings, authors, index, base),
    )
}

/// Compose the site's Atom 1.0 document from the cached envelope, live.
fn compose_atom(
    settings: &SiteSettings,
    authors: &AuthorDirectory,
    index: &ContentIndex,
    feed: &CachedFeed,
    base: &str,
) -> String {
    let channel = site_channel(settings, feed, base, FeedFormat::Atom);
    doc::atom(
        &channel,
        &post_entries(&feed.items, settings, authors, index, base),
    )
}

#[cfg(test)]
mod tests;
