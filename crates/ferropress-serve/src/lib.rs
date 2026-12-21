//! # ferropress-serve
//!
//! Static-first hybrid orchestration. Pages are pre-rendered to HTML and stored
//! through the [`BlobStore`] port; a regeneration loop consumes
//! [`RhypeStore::subscribe`] and regenerates ONLY the pages affected by each
//! change — never a full rebuild. Generation is deferred / on-demand:
//! render-on-first-request -> cache -> regenerate-on-change. The same change
//! subscription doubles as the multi-instance cache-invalidation broadcast.
//!
//! This crate owns the *policy* (what a change invalidates, what to re-render);
//! it delegates the actual block-tree -> HTML to `ferropress-render` and the page
//! chrome to `ferropress-theme`, and it never talks to a concrete store/blob
//! backend — only the [`RhypeStore`] / [`BlobStore`] ports.
//!
//! Two read paths live here:
//!   * [`content`] — the path resolver. [`resolve_path`] is the uncached
//!     SSR-on-demand render; [`serve_path`] is the **cache-first** hot path the
//!     HTTP fallback calls (try the prerender cache, render + populate on a miss).
//!   * [`ServeEngine`] — the change-driven regeneration loop: it consumes the
//!     change feed and write-throughs each affected page's HTML to the cache
//!     (or evicts it when an entity becomes unpublished).

use std::sync::Arc;

use ferropress_core::ports::{BlobKey, BlobStore};
use ferropress_core::query::{Change, ChangeKind, FeedEvent, SubscribeFilter};
use ferropress_core::store::RhypeStore;
use ferropress_core::value::{Object, TypeName, Value};
use ferropress_core::{
    BlockTree, COMMENT_TYPE, IMPORT_RECORD_TYPE, MEDIA_ALIAS_TYPE, MENU_ITEM_TYPE,
    MENU_LOCATION_TYPE, MENU_TYPE, PAGE_TYPE, POST_TYPE, REDIRECT_TYPE, SITE_FILE_TYPE,
    TAXONOMY_TYPE, TERM_TYPE, USER_TYPE,
};
use ferropress_render::CustomBlockRenderer;

pub mod analytics;
pub mod authors;
pub mod block_styles;
mod cache;
mod clock;
pub mod colors;
pub mod comment_counts;
pub mod comment_target;
pub mod content;
pub mod content_index;
pub mod datefmt;
pub mod enlarge;
mod evict;
pub mod feed;
mod feed_follower;
pub mod font_sizes;
pub mod forms;
mod front_links;
mod health;
pub mod hierarchy;
pub mod hook_bridge;
pub mod imported_links;
mod media_alias_feed;
pub mod media_aliases;
pub mod menus;
pub mod page_templates;
mod recent_comments;
mod redirect_feed;
pub mod redirects;
mod regen;
mod reload_feed;
mod resync;
pub mod robots;
pub mod scheduled;
pub mod search;
pub mod secrets;
mod setting_effects;
pub mod site_files;
#[cfg(test)]
use setting_effects::setting_reshapes_front;
pub mod settings;
mod site_url;
pub mod sitemap;
pub mod taxonomies;
pub mod templates;
pub mod themes;
pub mod wallclock;
pub mod widgets;

pub use authors::{AuthorDirectory, AuthorsHandle, load_author_directory};
pub use cache::{PrerenderCache, RenderTicket};
pub use clock::{Clock, ManualTime};
pub use comment_counts::{CommentCounts, CommentCountsHandle, CommentLedger, load_comment_counts};
pub use content::{
    Chrome, ChromeSnapshot, Features, FormResult, FormResultStatus, NOT_FOUND_TITLE, PostsPage,
    ResolveError, Resolved, author_archive_url, default_theme, default_theme_handle,
    is_author_archive, is_date_archive, published_page_by_id, render_form_result, render_not_found,
    render_preview, resolve_path, resolve_published_entity, root_listing_moved_to, serve_path,
    slug_from_path, status_page, strip_page_suffix,
};
pub use content::{
    ResultLinks, SEARCH_PAGE_PARAM, SEARCH_PARAM, SearchPage, render_search, search_href,
    search_page_count, search_per_page, search_title,
};
pub use content_index::{ContentEntry, ContentIndex, ContentIndexHandle, load_content_index};
pub use feed::{
    AuthorFeedRoute, FeedFormat, FeedRoute, author_feed_route, entry_feed_path, feed_route,
    serve_author_feed, serve_comments_feed, serve_entry_comments_feed, serve_feed, serve_term_feed,
};
pub use health::RegenHealth;
pub use hierarchy::{BackfillReport, backfill_page_paths, join_page_path};
pub use hook_bridge::{HookBridge, HookFeed};
pub use imported_links::{ImportedLinks, ImportedLinksHandle, ImportedTarget, load_imported_links};
pub use media_aliases::{MediaAliasHandle, MediaAliasMap, load_media_aliases};
pub use menus::{MAX_NAV_DEPTH, MenuHandle, MenuItemCtx, MenuNode, MenuSet, load_menus};
pub use redirects::{RedirectHandle, RedirectMap, RedirectTarget, load_redirects};
pub use resync::{RegenFeed, ResyncBackoff};
pub use robots::{ROBOTS_CONTENT_TYPE, compose_robots};
pub use scheduled::{Fired, Recovery, ScheduledPublisher};
pub use search::{SearchIndexHandle, load_search_index};
pub use settings::{
    SettingsHandle, load_site_settings, load_theme_values, load_values, overlay_settings,
};
pub use site_files::{
    SiteFileEntry, SiteFileHandle, SiteFileMap, load_site_file_at, load_site_files,
};
pub use sitemap::{SITEMAP_CONTENT_TYPE, SitemapDoc, serve_sitemap, sitemap_part_path};
pub use taxonomies::{TaxonomyHandle, TaxonomyInfo, TaxonomySet, TermEntry, load_taxonomies};
pub use themes::{ThemeHandle, ThemeRegistry};
pub use widgets::{
    INACTIVE_AREA, WidgetBoard, WidgetCtx, WidgetHandle, WidgetSpec, load_widget_board,
    widget_specs,
};

/// Identifies one prerendered output page. The serve cache is keyed by the path
/// (URL path -> `BlobKey`); a content change maps to the set of `OutputPage`s it
/// invalidates.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct OutputPage {
    /// Site-relative URL path, e.g. `"/blog/hello-world"`.
    pub path: String,
}

/// The `BlobKey` namespace prefix for prerendered pages. Keeps the rendered-HTML
/// cache in its own subtree of the blob root, away from media originals.
const CACHE_PREFIX: &str = "prerender";

/// What [`CACHE_PREFIX`] is on a server that can't take form posts and so bakes every form
/// closed ([`PrerenderCache::for_forms_closed`]).
const FORMS_CLOSED_CACHE_PREFIX: &str = "prerender-forms-closed";

/// The LISTING subtree every term-archive page is cached under — the unit of the
/// taxonomy slice's blunt subtree eviction (see
/// [`ServeEngine::evict_term_archives`]). Inside `listing/` (which no permalink
/// slug can reach — see [`cache_key`]) with its own `term/` segment, so evicting
/// every archive touches neither the front page, the feed, nor any permalink.
/// Archive keys are `{prefix}/{term_path}.html` (page 1) and
/// `{prefix}/{term_path}/page/{n}.html` — a term slugged `page` is unrepresentable
/// (reserved at create), so the two shapes can never collide.
pub(crate) const TERM_ARCHIVE_CACHE_PREFIX: &str = "prerender/listing/term";

/// The LISTING subtree every post's and page's own comments feed (`<permalink>/feed`) is
/// cached under, one envelope per entry keyed by its type and id
/// ([`feed::entry_comments_feed_cache_key`]): `{prefix}/post-{id}.json`, `{prefix}/page-{id}.json`.
/// Evicted one entry at a time on a comment change, and whole on `reading.feed_items`.
pub(crate) const ENTRY_COMMENTS_FEED_CACHE_PREFIX: &str = "prerender/listing/entry-comments";

/// Map a request path to its deterministic, traversal-safe prerender-cache key.
///
/// Two disjoint namespaces under `prerender/` keep LISTING pages apart from per-slug
/// PERMALINK pages so they can never collide:
///   * the site root `"/"` (empty slug) is a listing page → `prerender/listing/index.html`;
///   * any other path `"/<slug>"` is a permalink → `prerender/permalink/<slug>.html`.
///
/// The split is load-bearing: without it, a permalink whose slug is literally `index` (or a
/// nested slug) would map to `prerender/index.html`, the very key the front page would use —
/// silently defeating BOTH caches (each is deserialized as the other's type, rejected, and
/// re-rendered on every hit). Because permalinks live one namespace *below* the listing
/// pages, no slug can ever produce a listing key. Future listing pages (post archive, RSS/
/// Atom feed) join the `listing/` subtree; slugs can never reach it.
///
/// Determinism + collision safety within `permalink/`: distinct slugs map to distinct keys
/// because the slug is preserved verbatim inside the namespace. Traversal safety is layered:
///   * we strip the leading `/` ourselves, because the localfs adapter REJECTS a key with a
///     leading slash (it must be a relative path under the blob root);
///   * the [`BlobStore`] adapter is the real guard — it independently rejects `..`, NUL,
///     backslash, and absolute keys (see `ferropress-blob-localfs`), so a `../`-bearing slug
///     cannot escape `permalink/` into `listing/` or the blob root.
///
/// `.html` suffix so the on-disk cache is self-describing and never collides with a media key
/// of the same stem.
pub fn cache_key(path: &str) -> BlobKey {
    // Drop a single leading '/'; the prefix join re-introduces the separator.
    // Trailing '/' is also trimmed so "/a/" and "/a" share one cache entry,
    // matching `slug_from_path`'s trim (they resolve to the same page).
    let rel = path.trim_start_matches('/').trim_end_matches('/');
    if rel.is_empty() {
        // Site root / front page — a LISTING page, in its own reserved subtree that no
        // permalink slug can produce (see the collision note above).
        return BlobKey(format!("{CACHE_PREFIX}/listing/index.html"));
    }
    // A permalink page, one namespace below the listing pages.
    BlobKey(format!("{CACHE_PREFIX}/permalink/{rel}.html"))
}

/// The prerender-cache key for one page of a term archive. `term_path` is the archive's own
/// resolved chain (e.g. `"category/fiction"`, no leading/trailing slash — exactly the trimmed
/// string [`TaxonomySet::resolve_archive_path`](crate::TaxonomySet::resolve_archive_path)
/// consumed to find it), so the read path's claim-only-on-resolve routing and this key
/// derivation can never disagree — both key off the SAME trimmed chain. Page 1 is
/// suffix-free (`{prefix}/{term_path}.html`, the D1 shape — unchanged, so no D1 blob needs
/// migrating); page ≥2 gets the structural `/page/{n}` suffix ([`TERM_ARCHIVE_CACHE_PREFIX`]'s
/// doc anticipated both shapes). A term slugged `page` is unrepresentable (reserved at
/// create), so the two shapes can never collide with each other or with a real term chain.
pub(crate) fn archive_cache_key(term_path: &str, page: usize) -> BlobKey {
    if page <= 1 {
        BlobKey(format!("{TERM_ARCHIVE_CACHE_PREFIX}/{term_path}.html"))
    } else {
        BlobKey(format!(
            "{TERM_ARCHIVE_CACHE_PREFIX}/{term_path}/page/{page}.html"
        ))
    }
}

/// The LISTING subtree every date-archive page is cached under (`/{yyyy}[/{mm}[/{dd}]]` and
/// their `/page/{n}` pages) — the unit of [`ServeEngine::evict_date_archives`]'s blunt subtree
/// eviction, apart from the term archives so a term edit leaves them alone.
pub(crate) const DATE_ARCHIVE_CACHE_PREFIX: &str = "prerender/listing/date";

/// The prerender-cache key for one page of a date archive. `period_path` is the period's own
/// canonical path (`"2024"`, `"2024/03"`, `"2024/03/15"`); page ≥2 adds `/page/{n}`. Periods
/// are all digits, so `page/{n}` can never be mistaken for one.
pub(crate) fn date_archive_cache_key(period_path: &str, page: usize) -> BlobKey {
    if page <= 1 {
        BlobKey(format!("{DATE_ARCHIVE_CACHE_PREFIX}/{period_path}.html"))
    } else {
        BlobKey(format!(
            "{DATE_ARCHIVE_CACHE_PREFIX}/{period_path}/page/{page}.html"
        ))
    }
}

/// The LISTING subtree every author archive is cached under (`/author/{slug}`, its
/// `/page/{n}` pages and its feed) — the unit of [`ServeEngine::evict_author_archives`]'s
/// blunt subtree eviction.
pub(crate) const AUTHOR_ARCHIVE_CACHE_PREFIX: &str = "prerender/listing/author";

/// The prerender-cache key for one page of the archive of the author whose slug is `slug`;
/// page ≥2 adds `/page/{n}`. A slug has no `/`, so neither can be mistaken for another
/// author's, nor for the feed's key ([`author_feed_cache_key`]).
pub(crate) fn author_archive_cache_key(slug: &str, page: usize) -> BlobKey {
    if page <= 1 {
        BlobKey(format!("{AUTHOR_ARCHIVE_CACHE_PREFIX}/{slug}.html"))
    } else {
        BlobKey(format!(
            "{AUTHOR_ARCHIVE_CACHE_PREFIX}/{slug}/page/{page}.html"
        ))
    }
}

/// The prerender-cache key of the feed of the author whose slug is `slug`.
pub(crate) fn author_feed_cache_key(slug: &str) -> BlobKey {
    BlobKey(format!("{AUTHOR_ARCHIVE_CACHE_PREFIX}/{slug}/feed.json"))
}

/// The LISTING subtree every home-pagination page BEYOND page 1 is cached under. Page 1 stays
/// at [`cache_key`]`("/")` (`prerender/listing/index.html`, unchanged since before pagination
/// existed — no blob migration for the common case); page ≥2 lives here instead, in its OWN
/// reserved subtree, so widening/narrowing `posts_per_page` (or any change that reshapes the
/// front page) can blunt-evict every later home page in one prefix invalidation without touching
/// page 1's key, the feed, or any permalink/term-archive blob. `page` (the reserved top-level
/// slug — see `RESERVED_TOP_LEVEL_SLUGS` in `ferropress-http`) can never be a real Post/Page
/// slug, so this subtree can never collide with permalink space either.
pub(crate) const HOME_PAGINATION_CACHE_PREFIX: &str = "prerender/listing/page";

/// The prerender-cache key for home-listing page `page` (≥2 — page 1 uses [`cache_key`]`("/")`
/// instead; callers must not call this for page 1).
pub(crate) fn home_page_cache_key(page: usize) -> BlobKey {
    debug_assert!(page >= 2, "home page 1 uses cache_key(\"/\"), not this key");
    BlobKey(format!("{HOME_PAGINATION_CACHE_PREFIX}/{page}.html"))
}

/// The prerender-cache key for page `page` (1-based) of the posts page's listing
/// (`reading.page_for_posts`): `…/page/posts/{page}.html`. It lives inside the home-pagination
/// subtree, so the same blunt eviction that refreshes the root's later pages (every post
/// change, a `posts_per_page` change, a plugin change) refreshes all of it. It is its own key,
/// never the root's page-`n` key: the root does not paginate beside a static front page, and a
/// shared key would let `/page/{n}` serve the posts page's cached listing. Keyed on the page
/// NUMBER only, never the posts page's path or id: the rows don't depend on which page shows
/// them, so a rename, a re-parent or a new posts page needs no eviction.
pub(crate) fn posts_listing_cache_key(page: usize) -> BlobKey {
    BlobKey(format!(
        "{HOME_PAGINATION_CACHE_PREFIX}/posts/{}.html",
        page.max(1)
    ))
}

/// The prerender-cache key for an [`OutputPage`]. Thin wrapper over [`cache_key`]
/// keyed on the page's path, so the regen loop and the read path derive the SAME
/// key for a given page.
fn page_blob_key(page: &OutputPage) -> BlobKey {
    cache_key(&page.path)
}

/// The cache PATH KEY carried on a change's JSON `fields`: for a `Page` its full nested
/// materialized `path` (`fields.path`), else the `slug` (`fields.slug`, a flat `Post`).
/// The engine publishes the changed scalar fields (incl. on delete), so the regen loop
/// derives a page's cache path straight from the change — no extra store read, and the
/// only way to know a *deleted* object's path. A Page keys on `path` because its public
/// URL is nested (`/parent/child`), not `/<slug>`.
fn cache_path_key_from_change(change: &Change) -> Option<String> {
    change
        .fields
        .as_ref()
        .and_then(|f| f.get(output_path_field(change.type_name.as_str())))
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

/// Which scalar field carries a content object's cache path key: a `Page`'s full nested
/// materialized `path`, else a flat `Post`'s `slug`. Single source of the Page-vs-Post
/// rule shared by [`cache_path_key_from_change`] (reads it off a change's JSON snapshot)
/// and [`object_output_path`] (reads it off a scanned store `Object`), so a key derived
/// from the feed and one derived from a scan are byte-identical.
fn output_path_field(type_name: &str) -> &'static str {
    if type_name == PAGE_TYPE {
        "path"
    } else {
        "slug"
    }
}

/// The cache PATH KEY for a content object read from the store — the store-side analogue
/// of [`cache_path_key_from_change`]. `None` when the field is absent/empty (no permalink
/// to key a cache entry on).
fn object_output_path(type_name: &str, obj: &Object) -> Option<String> {
    match obj.get(output_path_field(type_name)) {
        Some(Value::String(s)) if !s.is_empty() => Some(s.clone()),
        _ => None,
    }
}

/// Drives prerender + incremental regeneration over the ports.
///
/// Holds the collaborators the *envelope* build needs: the store (to read the
/// changed entity + its metadata), the prerender cache (to write-through / evict), and
/// the custom-block renderer (to resolve plugin blocks) — so a regenerated
/// envelope is byte-for-byte what a fresh [`serve_path`] render would cache. The
/// chrome is NOT produced here: it is composed live at request time, so the regen
/// loop needs no theme host (and a settings change never triggers regeneration).
pub struct ServeEngine {
    store: Arc<dyn RhypeStore>,
    /// The prerender cache over the injected blob store, with this instance's cache clock
    /// (see [`cache`]). Share it with the read path via
    /// [`prerender_cache`](Self::prerender_cache).
    cache: PrerenderCache,
    custom: Arc<dyn CustomBlockRenderer>,
    /// The live site-settings snapshot the read path composes chrome from. When
    /// present, a `Setting` change on the feed refreshes it (see
    /// [`apply_change`](Self::apply_change)); `None` (tests, a public-only boot
    /// without settings wired) simply skips the refresh. This is the SAME handle
    /// the HTTP read path holds, so a refresh here is visible there.
    settings: Option<SettingsHandle>,
    /// The live author directory the read path resolves post bylines from. When
    /// present, a `User` change on the feed refreshes it (see
    /// [`apply_change`](Self::apply_change)) — so an author rename is reflected on
    /// the public site with NO page regeneration (the byline name is composed live,
    /// like chrome). `None` (tests, a boot without authors wired) skips the refresh;
    /// unresolved ids simply render as no byline. Same handle the read path holds.
    authors: Option<AuthorsHandle>,
    /// The live redirect table the HTTP read path 301s a moved URL from. When present,
    /// [`start_regen`](Self::start_regen) opens a feed of `Redirect` changes and
    /// [`run_regen`](Self::run_regen) follows it beside the loop, fully reloading the table on
    /// each change ([`redirect_feed`]) — so a rename's 301 takes effect on every instance with
    /// no page regeneration, and without waiting for the loop's queued cache work. `None`
    /// (tests, a boot without redirects wired) skips the reload; the table stays empty. Same
    /// handle the HTTP read path holds.
    redirects: Option<RedirectHandle>,
    /// The live media-alias table the HTTP read path 301s a media item's old upload paths
    /// from. When present, [`start_regen`](Self::start_regen) opens a feed of `MediaAlias`
    /// changes and `Media` deletes, and [`run_regen`](Self::run_regen) follows it beside the
    /// loop, applying each change to the table in place ([`media_alias_feed`]) — so an alias
    /// is answered without waiting for the loop's queued cache work. `None` (tests, a boot
    /// without aliases wired) skips it. Same handle the HTTP read path holds.
    media_aliases: Option<MediaAliasHandle>,
    /// The live site-file table the HTTP page fallback serves site files from. When present,
    /// [`start_regen`](Self::start_regen) opens a feed of `SiteFile` changes and
    /// [`run_regen`](Self::run_regen) follows it beside the loop, reloading the table on each
    /// change ([`site_files`]). `None` (tests, a boot without site files wired) skips it.
    /// Same handle the HTTP read path holds.
    site_files: Option<SiteFileHandle>,
    /// The live table of what the site's imports made of each WordPress ID, which the HTTP read
    /// path answers `/?p=42` from ([`imported_links`]). When present, the regen loop applies
    /// each `ImportRecord` change to it. `None` (tests) skips it; no ID link is answered. Same
    /// handle the HTTP read path holds.
    imported_links: Option<ImportedLinksHandle>,
    /// The live public theme the read path frames pages with. When present, an
    /// `appearance.theme` change on the feed rebuilds + swaps it (see
    /// [`apply_change`](Self::apply_change)) — so switching theme takes effect with no
    /// restart and, because cached envelopes hold theme-agnostic body HTML, no page-cache
    /// eviction. `None` (tests, a boot without a theme wired) skips the swap. Same handle
    /// the HTTP read path holds, so a swap here is visible there.
    theme: Option<ThemeHandle>,
    /// The live nav-menu set the read path frames every page's navigation from. When
    /// present, a `Menu`/`MenuItem`/`MenuLocation` change on the feed FULL-reloads it (see
    /// [`apply_change`](Self::apply_change)) — and evicts NO page: menus are live chrome, so a
    /// menu edit is reflected on the next request without regenerating a single cached page.
    /// `None` (tests, a boot without menus wired) skips the reload. Same handle the HTTP read
    /// path holds.
    menus: Option<menus::MenuHandle>,
    /// The live content index the read path resolves nav targets (Post/Page id → href+title)
    /// from. When present, a `Post`/`Page` change on the feed updates it incrementally (see
    /// [`apply_change`](Self::apply_change)) ALONGSIDE the existing cache eviction — so a page
    /// rename/publish is reflected in every menu that targets it with no menu edit and no menu
    /// reload. `None` (tests) skips the update; targets resolve to nothing. Same handle the
    /// HTTP read path holds.
    content_index: Option<content_index::ContentIndexHandle>,
    /// The live keyword-search index the results page and `/api/search` read. When present, a
    /// `Post`/`Page` change on the feed updates it in place, beside the content index. `None`
    /// (tests) skips it. Same handle the HTTP read path holds.
    search_index: Option<search::SearchIndexHandle>,
    /// The live approved-comment counts the read path composes `comment_count` from. When
    /// present, every `Comment` change on the feed updates it, and a `Post`/`Page` delete
    /// forgets that entry's comments; no cached page is evicted for either. `None` (tests)
    /// skips the update; every count reads zero. Same handle the HTTP read path holds.
    comment_counts: Option<comment_counts::CommentCountsHandle>,
    /// The live taxonomy set the read path resolves term archives, chips, and nav Term
    /// targets from. When present, a `Taxonomy`/`Term` change on the feed FULL-reloads it
    /// (see [`apply_change`](Self::apply_change)); the SAME change also blunt-evicts the
    /// whole term-archive cache subtree (`prerender/listing/term/`) — that eviction is NOT
    /// gated on the handle (the read path caches archives regardless). `None` (tests) skips
    /// the reload; no archive resolves. Same handle the HTTP read path holds.
    taxonomies: Option<taxonomies::TaxonomyHandle>,
    /// How a gap rebuild spaces its retries (see [`with_resync_backoff`](Self::with_resync_backoff)).
    resync_backoff: ResyncBackoff,
    /// The live widget board the read path frames every page's widget areas from. When
    /// present, it is rebuilt on a `Widget` change and on any change to a type the placed
    /// widgets read (see [`WidgetBoard::depends_on`]) — after the change's other effects, so
    /// a rebuild never reads around them. No page is evicted: widget areas are live chrome.
    /// `None` (tests) skips the rebuild. Same handle the HTTP read path holds.
    widgets: Option<WidgetHandle>,
    /// Keeps the theme handle serving every theme's stored live revision (theme editing):
    /// refreshed on each `ThemeState` change, and reloaded on subscribe and after a gap.
    /// `None` (tests) serves the themes dir only.
    live_themes: Option<themes::live::LiveThemes>,
}

impl ServeEngine {
    /// Build the engine over the injected ports + the custom-block renderer. The
    /// concrete adapters (plugin host) are chosen in `ferropress-server` (the
    /// composition root), never here.
    pub fn new(
        store: Arc<dyn RhypeStore>,
        blobs: Arc<dyn BlobStore>,
        custom: Arc<dyn CustomBlockRenderer>,
    ) -> Self {
        Self {
            store,
            cache: PrerenderCache::new(blobs),
            custom,
            settings: None,
            authors: None,
            redirects: None,
            media_aliases: None,
            site_files: None,
            imported_links: None,
            theme: None,
            menus: None,
            content_index: None,
            search_index: None,
            comment_counts: None,
            taxonomies: None,
            resync_backoff: ResyncBackoff::default(),
            widgets: None,
            live_themes: None,
        }
    }

    /// The prerender cache this engine keeps current. Hand a clone to every read path that
    /// serves from the same blob store (the HTTP state), so request renders carry this
    /// engine's cache clock: see [`PrerenderCache`].
    pub fn prerender_cache(&self) -> &PrerenderCache {
        &self.cache
    }

    /// Wire the live [`SettingsHandle`] so the regen loop refreshes it whenever a
    /// `Setting` changes on the feed. Pass the SAME handle the HTTP read path
    /// holds (the composition root creates one and shares it), so a settings edit
    /// is reflected on the public site without any page-cache regeneration.
    ///
    /// Call it before [`prerender_cache`](Self::prerender_cache): a server whose settings
    /// say it can't take form posts keeps a page cache of its own.
    pub fn with_settings(mut self, settings: SettingsHandle) -> Self {
        let forms_closed = settings.current().forms_unavailable;
        self.cache = self.cache.for_forms_closed(forms_closed);
        self.settings = Some(settings);
        self
    }

    /// Wire the live [`AuthorsHandle`] so the regen loop refreshes it whenever a
    /// `User` changes on the feed. Pass the SAME handle the HTTP read path holds, so
    /// an author rename is reflected in every post's byline on the next request
    /// without regenerating a single cached page (the byline name is composed live).
    pub fn with_authors(mut self, authors: AuthorsHandle) -> Self {
        self.authors = Some(authors);
        self
    }

    /// Wire the live [`RedirectHandle`] so it is reloaded whenever a `Redirect` changes on
    /// the feed (followed beside the regen loop, see [`run_regen`](Self::run_regen)). Pass the
    /// SAME handle the HTTP read path holds, so a rename's 301 is honored on the public site
    /// without any page regeneration.
    pub fn with_redirects(mut self, redirects: RedirectHandle) -> Self {
        self.redirects = Some(redirects);
        self
    }

    /// Wire the live [`MediaAliasHandle`] so it is kept current off its own feed, followed
    /// beside the regen loop (see [`run_regen`](Self::run_regen)). Pass the SAME handle the
    /// HTTP read path holds, so an alias written on any instance is answered on every one.
    pub fn with_media_aliases(mut self, aliases: MediaAliasHandle) -> Self {
        self.media_aliases = Some(aliases);
        self
    }

    /// Wire the live [`SiteFileHandle`] so it is reloaded off its own feed, followed beside
    /// the regen loop (see [`run_regen`](Self::run_regen)). Pass the SAME handle the HTTP read
    /// path holds, so a file uploaded on any instance is served on every one.
    pub fn with_site_files(mut self, site_files: SiteFileHandle) -> Self {
        self.site_files = Some(site_files);
        self
    }

    /// Wire the live [`ImportedLinksHandle`] so the regen loop keeps it current off each
    /// `ImportRecord` change. Pass the SAME handle the HTTP read path holds, so an item's old
    /// ID link works as soon as it is imported.
    pub fn with_imported_links(mut self, links: ImportedLinksHandle) -> Self {
        self.imported_links = Some(links);
        self
    }

    /// Wire the live [`ThemeHandle`] so the regen loop rebuilds + swaps it whenever the
    /// `appearance.theme` setting changes on the feed. Pass the SAME handle the HTTP read
    /// path holds, so switching theme re-frames every page on the next request without a
    /// restart and without regenerating a single cached page (the chrome — the whole theme
    /// — is composed live; envelopes are theme-agnostic).
    pub fn with_theme(mut self, theme: ThemeHandle) -> Self {
        self.theme = Some(theme);
        self
    }

    /// Wire the live [`MenuHandle`](menus::MenuHandle) so the regen loop FULL-reloads it
    /// whenever a `Menu`/`MenuItem`/`MenuLocation` changes on the feed. Pass the SAME handle
    /// the HTTP read path holds, so a menu edit re-frames every page's navigation on the next
    /// request — evicting no cached page (menus are live chrome).
    pub fn with_menus(mut self, menus: menus::MenuHandle) -> Self {
        self.menus = Some(menus);
        self
    }

    /// Wire the live [`ContentIndexHandle`](content_index::ContentIndexHandle) so the regen
    /// loop keeps it current whenever a `Post`/`Page` changes on the feed. Pass the SAME
    /// handle the HTTP read path holds, so a page rename/publish is reflected in every menu
    /// that targets it (the target's live href/title) with no menu edit.
    pub fn with_content_index(mut self, content_index: content_index::ContentIndexHandle) -> Self {
        self.content_index = Some(content_index);
        self
    }

    /// Wire the live [`SearchIndexHandle`](search::SearchIndexHandle) so the regen loop keeps
    /// it current on every `Post`/`Page` change and reseeds it after a feed gap. Pass the SAME
    /// handle the HTTP read path searches.
    pub fn with_search_index(mut self, search_index: search::SearchIndexHandle) -> Self {
        self.search_index = Some(search_index);
        self
    }

    /// Wire the live [`CommentCountsHandle`](comment_counts::CommentCountsHandle) so the regen
    /// loop keeps every entry's approved-comment count current off the feed. Pass the SAME
    /// handle the HTTP read path holds, so approving, unapproving, spamming or deleting a
    /// comment shows in `comment_count` on the next request with no page rebuilt.
    pub fn with_comment_counts(mut self, counts: comment_counts::CommentCountsHandle) -> Self {
        self.comment_counts = Some(counts);
        self
    }

    /// Wire the live [`TaxonomyHandle`](taxonomies::TaxonomyHandle) so the regen loop
    /// FULL-reloads it whenever a `Taxonomy`/`Term` changes on the feed. Pass the SAME handle
    /// the HTTP read path holds, so a term rename/re-parent re-resolves every chip, archive
    /// heading, and nav Term target on the next request. (The accompanying blunt archive-cache
    /// evict runs whether or not a handle is wired.)
    pub fn with_taxonomies(mut self, taxonomies: taxonomies::TaxonomyHandle) -> Self {
        self.taxonomies = Some(taxonomies);
        self
    }

    /// Space a gap rebuild's retries of a failed step by `backoff` instead of the default
    /// ([`ResyncBackoff::default`]).
    pub fn with_resync_backoff(mut self, backoff: ResyncBackoff) -> Self {
        self.resync_backoff = backoff;
        self
    }

    /// Wire the live [`WidgetHandle`] so the regen loop rebuilds the board whenever a change
    /// can alter a widget area. Pass the SAME handle the HTTP read path holds, so a widget
    /// edit (or a newly published post a Recent Posts widget lists) re-frames every page on
    /// the next request, evicting no cached page.
    pub fn with_widgets(mut self, widgets: WidgetHandle) -> Self {
        self.widgets = Some(widgets);
        self
    }

    /// Keep `live_themes`' handle serving every theme's stored live revision: the regen loop
    /// refreshes a theme on each change to its `ThemeState`, and reloads them all when it
    /// subscribes and after a change-feed gap. Wire the same handle as
    /// [`with_theme`](Self::with_theme).
    pub fn with_live_themes(mut self, live_themes: themes::live::LiveThemes) -> Self {
        self.live_themes = Some(live_themes);
        self
    }

    /// Build the cache envelope for a single output page, or `None` if no
    /// PUBLISHED entity backs it.
    ///
    /// Reuses the exact read-path build ([`content::build_page`]): block tree ->
    /// HTML via `ferropress-render` + the media rewrite + the object metadata, with
    /// `custom` resolving plugin blocks. Routing through the same code keeps a
    /// regenerated envelope byte-for-byte identical to an on-demand [`serve_path`]
    /// render of the same path. `Ok(None)` (unpublished/absent) is the signal
    /// `regen_loop` turns into a cache eviction. Chrome is composed later, live,
    /// from the current settings. The one setting the envelope does depend on is the
    /// typography its body is baked with ([`content::typography`]), read from the current
    /// settings here; a change of it evicts every envelope (the regen loop's typography gate).
    pub(crate) async fn build_page(
        &self,
        page: &OutputPage,
    ) -> ferropress_core::error::Result<Option<content::CachedPage>> {
        let bake = self
            .settings
            .as_ref()
            .map(|settings| content::Bake::of(&settings.current()))
            .unwrap_or_default();
        content::build_page(&self.store, self.custom.as_ref(), bake, &page.path).await
    }
}

#[cfg(test)]
mod tests;
