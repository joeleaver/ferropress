//! The shared application state every handler gets ([`AppState`]): the injected data ports,
//! the live handles the read path and the regen loop share, the plugin seams, and the locks
//! that serialize the admin's multi-row writes.

use std::path::PathBuf;
use std::sync::Arc;

use ferropress_core::hook::{HookDispatcher, NoHooks};
use ferropress_core::ports::BlobStore;
use ferropress_core::store::RhypeStore;
use ferropress_render::{CustomBlockRenderer, NoCustomBlocks};
use ferropress_render_form::{NoPlugins, PluginCatalog};
use ferropress_serve::themes::stored::LocalThemesHandle;
use ferropress_serve::{
    AuthorsHandle, ChromeSnapshot, Clock, CommentCountsHandle, ContentIndexHandle, Features,
    ImportedLinksHandle, MediaAliasHandle, MenuHandle, PrerenderCache, RedirectHandle,
    ScheduledPublisher, SearchIndexHandle, SettingsHandle, SiteFileHandle, TaxonomyHandle,
    ThemeHandle, WidgetHandle,
};

use crate::admin::AdminConfig;

/// Shared HTTP application state, cloned into every axum handler. Holds the
/// injected data ports plus the render-side collaborators the SSR fallback needs
/// (the theme host). The router itself is owned.
///
/// `ThemeEngine` is not `Clone` and registering its templates per-request is
/// wasteful, so it is built once at boot and held in a live [`ThemeHandle`] — an
/// `Arc`-swapped engine the read path clones per render and the regen loop rebuilds
/// on an `appearance.theme` change, so a theme switch takes effect with no restart.
#[derive(Clone)]
pub struct AppState {
    /// The typed object store (page resolution + island API).
    pub store: Arc<dyn RhypeStore>,
    /// Prerendered HTML, media originals and their variants.
    pub blobs: Arc<dyn BlobStore>,
    /// Makes and keeps media items' responsive variants (`crate::media::variants`), over
    /// `store` and `blobs`: on upload, on a request for one not stored yet, and in the
    /// boot-time sweep the composition root starts.
    pub media_variants: crate::media::MediaVariants,
    /// The prerender cache the public read path serves from and writes through to, over
    /// `blobs`. Share the `ServeEngine`'s via
    /// [`with_prerender_cache`](Self::with_prerender_cache), so request renders carry the
    /// regen loop's cache clock; a state left with its own cache is never stale, only less
    /// cached (see [`PrerenderCache`]).
    pub cache: PrerenderCache,
    /// The live public theme the read path frames pages with. The SAME handle is given to
    /// the `ServeEngine` regen loop, which rebuilds + swaps it on an `appearance.theme`
    /// change — so switching theme is reflected on the next request without a restart and
    /// without page regeneration (envelopes hold theme-agnostic body HTML; the theme chrome
    /// is composed live). Cloned per render via [`ThemeHandle::current`].
    pub theme: ThemeHandle,
    /// What this instance's themes dir holds, by theme id, as its latest folder scan found
    /// it: the answer to "what are this server's own files" in a theme's status
    /// (`StoredThemes::status`) and a choice of this server's files
    /// (`RebaseTarget::Files`), for the theme routes and tools to read. The composition root
    /// gives a clone of this handle to the theme base check, which refreshes it at boot and
    /// after each theme-development reload; empty until then.
    pub local_themes: LocalThemesHandle,
    /// The live site-settings snapshot the public read path composes chrome from.
    /// The SAME handle is given to the `ServeEngine` regen loop, which refreshes it
    /// on a `Setting` change — so a settings edit is reflected on the public site
    /// with no page regeneration. Defaults to the schema defaults until the
    /// composition root seeds it via [`with_settings`](Self::with_settings).
    pub settings: SettingsHandle,
    /// The live author directory the public read path resolves post bylines from.
    /// The SAME handle is given to the `ServeEngine` regen loop, which refreshes it
    /// on a `User` change — so an author rename is reflected in every post's byline
    /// without page regeneration. Defaults to an empty directory (unresolved ids
    /// render as no byline) until the composition root seeds it via
    /// [`with_authors`](Self::with_authors).
    pub authors: AuthorsHandle,
    /// The live redirect table the page fallback 301s a moved URL from. The SAME handle is
    /// given to the `ServeEngine`, which reloads it on a `Redirect` change (on its own feed,
    /// beside the regen loop, so it never waits for queued cache work) — so a
    /// rename's 301 is honored without page regeneration. Defaults to an empty table (no path
    /// redirects) until the composition root seeds it via [`with_redirects`](Self::with_redirects).
    pub redirects: RedirectHandle,
    /// The live media-alias table the page fallback 301s a media item's old upload paths
    /// from, when nothing else answers the path (`ferropress_core::media_aliases`). The SAME
    /// handle is given to the `ServeEngine` regen loop, which keeps it current. Empty until
    /// the composition root seeds it via [`with_media_aliases`](Self::with_media_aliases).
    pub media_aliases: MediaAliasHandle,
    /// The live site-file table the page fallback serves site files from, before anything
    /// else it answers (`ferropress_core::site_files`). The SAME handle is given to the
    /// `ServeEngine` regen loop, which keeps it current. Empty until the composition root
    /// seeds it via [`with_site_files`](Self::with_site_files).
    pub site_files: SiteFileHandle,
    /// What the site's imports made of each WordPress ID, which the page fallback answers
    /// `/?p=42` from ([`crate::wordpress_links`]). The SAME handle is given to the
    /// `ServeEngine` regen loop, which keeps it current. Empty (no ID link is answered) until
    /// the composition root seeds it via [`with_imported_links`](Self::with_imported_links).
    pub imported_links: ImportedLinksHandle,
    /// The live nav-menu set the public read path frames every page's navigation from. The
    /// SAME handle is given to the `ServeEngine` regen loop, which full-reloads it on a
    /// `Menu`/`MenuItem`/`MenuLocation` change — so a menu edit re-frames the nav with no page
    /// regeneration (menus are live chrome). Defaults to an empty set (every location falls
    /// back to its theme default) until seeded via [`with_menus`](Self::with_menus).
    pub menus: MenuHandle,
    /// The live content index the read path resolves nav targets (Post/Page id → href+title)
    /// from. The SAME handle is given to the `ServeEngine` regen loop, which keeps it current
    /// on a `Post`/`Page` change — so a page rename/publish is reflected in every menu
    /// targeting it with no menu edit. Defaults to an empty index (targets resolve to nothing)
    /// until seeded via [`with_content_index`](Self::with_content_index).
    pub content_index: ContentIndexHandle,
    /// The live keyword search index the results page (`/?s=`), `/api/search` on a store
    /// without semantic search and MCP's `search_content` answer from. The SAME handle is given
    /// to the `ServeEngine` regen loop, which keeps it current on a `Post`/`Page` change.
    /// Empty (every search finds nothing) until seeded via
    /// [`with_search_index`](Self::with_search_index).
    pub search_index: SearchIndexHandle,
    /// The live approved-comment counts templates read as `comment_count`. The SAME handle is
    /// given to the `ServeEngine` regen loop, which seeds it in `start_regen` and keeps it
    /// current on every `Comment` change, so moderation shows with no page rebuilt. Defaults
    /// to no counts (every entry reads zero) until shared via
    /// [`with_comment_counts`](Self::with_comment_counts).
    pub comment_counts: CommentCountsHandle,
    /// The live taxonomy set the read path resolves term archives, post chips, and nav
    /// `Term` targets from. The SAME handle is given to the `ServeEngine` regen loop, which
    /// full-reloads it on a `Taxonomy`/`Term` change — so a re-parent, rename, or new term is
    /// reflected on the public site with no page regeneration (the archive page itself is
    /// evicted separately; this handle only backs live resolution). Defaults to an empty set
    /// (no term resolves) until the composition root seeds it via
    /// [`with_taxonomies`](Self::with_taxonomies).
    pub taxonomies: TaxonomyHandle,
    /// The live widget board the public read path frames every page's widget areas from. The
    /// SAME handle is given to the `ServeEngine` regen loop, which rebuilds it on a `Widget`
    /// change and on any change to data a placed widget reads — so a widget edit re-frames
    /// every page with no page regeneration (widgets are live chrome). Defaults to an empty
    /// board until seeded via [`with_widgets`](Self::with_widgets).
    pub widgets: WidgetHandle,
    /// Directory holding the built wasm island bundle (the `wasm-bindgen` output
    /// of `ferropress-islands`). When set, it is served at `/_fp/islands`; `None`
    /// (e.g. in tests) simply omits that route.
    pub islands_dir: Option<PathBuf>,
    /// Resolves `BlockKind::Custom` (plugin) blocks during page render. Defaults to
    /// [`NoCustomBlocks`] (custom blocks render as placeholders); the composition
    /// root injects the plugin host via [`with_custom_renderer`](Self::with_custom_renderer).
    pub custom: Arc<dyn CustomBlockRenderer>,
    /// Runs WP-style hooks (e.g. the `comment.create` moderation filter). Defaults
    /// to [`NoHooks`] (every event passes through unchanged); the composition root
    /// injects the plugin host via [`with_hook_dispatcher`](Self::with_hook_dispatcher).
    pub hooks: Arc<dyn HookDispatcher>,
    /// Lists loaded plugins + their config schemas for the admin's plugin-config
    /// surface. Defaults to [`NoPlugins`] (no plugin is configurable — the plugin
    /// routes answer an empty list / 404); the composition root injects the plugin
    /// host via [`with_plugin_catalog`](Self::with_plugin_catalog).
    pub plugins: Arc<dyn PluginCatalog>,
    /// Admin API + SPA configuration (signing key, bundle dir, cookie policy). When
    /// `None`, NO `/admin*` route is mounted — a public-only deployment. Injected by
    /// the composition root via [`with_admin`](Self::with_admin).
    pub admin: Option<AdminConfig>,
    /// Serializes page-hierarchy-mutating admin writes (create/save that touch `parent`/`slug`
    /// → the materialized `path`). Held across the cycle-check + path-uniqueness pre-flight and
    /// the writes so two concurrent re-parents can't race into a cycle or a duplicate path. A
    /// process-wide lock shared by every cloned handler; page edits are infrequent, so the
    /// contention is negligible (posts are unaffected — they have no hierarchy).
    pub hierarchy_lock: Arc<tokio::sync::Mutex<()>>,
    /// Serializes nav-menu-tree-mutating admin writes (the whole-tree items reconcile + a
    /// location assignment) so the in-memory forest validation + the N per-item writes are
    /// atomic w.r.t. a concurrent submission of the same menu. Deliberately SEPARATE from
    /// [`hierarchy_lock`](Self::hierarchy_lock) — a menu reorder and a page re-parent are
    /// unrelated and must not contend. Menu edits are rare, so this is near-uncontended.
    pub menu_lock: Arc<tokio::sync::Mutex<()>>,
    /// Serializes taxonomy/term-mutating admin writes (term CRUD's per-sibling slug
    /// uniqueness pre-check + create-then-link, and the post save's inline tag creation)
    /// so two concurrent creates can't both pass the app-level uniqueness check —
    /// `Term.slug` is `@indexed`, NOT `@unique` (the same slug may exist in different
    /// taxonomies / under different parents), so the engine enforces nothing and the
    /// pre-check + write must be atomic.
    ///
    /// It ALSO serializes the bidirectional term-archive-vs-page-path collision guard:
    /// the term side checks page paths and the page side checks term archive paths, so
    /// BOTH sides' check + row commit must run under this one lock or each side's check
    /// can pass before the other's commit. Hence a sanctioned lock nesting: the page
    /// handlers acquire [`hierarchy_lock`](Self::hierarchy_lock), then
    /// [`redirect_lock`](Self::redirect_lock), THEN `taxonomy_lock`, and a post write
    /// that takes `redirect_lock` assigns terms (taking `taxonomy_lock`) inside it. The
    /// one order is **hierarchy → redirect → taxonomy**, never the reverse (a term
    /// create, update or delete takes `redirect_lock` then `taxonomy_lock`, the Redirects
    /// API and site files only `redirect_lock`, so no cycle is possible).
    /// [`menu_lock`](Self::menu_lock) is never combined with any of them.
    /// Term/page edits are rare, so this is near-uncontended.
    pub taxonomy_lock: Arc<tokio::sync::Mutex<()>>,
    /// Serializes `Widget`-mutating admin writes (per-widget create/update/delete +
    /// the whole-board order PUT) so the capacity caps (`MAX_WIDGETS_PER_AREA`/
    /// `MAX_WIDGETS_TOTAL`) and the order PUT's structural checks are atomic w.r.t.
    /// a concurrent widget write. ISOLATED — a `Widget` has NO relations, so it
    /// touches no page, term, or menu row: this lock is NEVER acquired nested with
    /// [`hierarchy_lock`](Self::hierarchy_lock), [`taxonomy_lock`](Self::taxonomy_lock),
    /// or [`menu_lock`](Self::menu_lock), and none of those three is ever acquired
    /// while holding this one — the only sanctioned nesting remains
    /// `hierarchy_lock` → `redirect_lock` → `taxonomy_lock` documented above; this lock
    /// joins the lock set as an independent leaf. Widget edits are rare, so this is
    /// near-uncontended.
    pub widget_lock: Arc<tokio::sync::Mutex<()>>,
    /// Serializes the admin Users writes (create, role/profile edit, password
    /// reset, delete) so the guards that read other rows first — the last
    /// Administrator, the caller still being an Administrator, a free username —
    /// hold when the write lands. Without it, two Administrators demoting each other
    /// at once would both pass and leave the site with none. A fifth independent
    /// leaf: never held together with any other lock here. The profile endpoints
    /// (a user editing only their own row) don't take it.
    pub user_lock: Arc<tokio::sync::Mutex<()>>,
    /// Serializes comment moderation writes (a status action, a permanent delete) so the
    /// status check each one makes and the write it guards can't interleave with another
    /// moderator's. A public reply also holds it from its parent check until it is
    /// linked, so a permanent delete of the parent can't cascade over it. A sixth
    /// independent leaf: never held together with any other lock.
    pub comment_lock: Arc<tokio::sync::Mutex<()>>,
    /// Serializes the admin Redirects writes (create, edit, delete) so the checks that read
    /// the other rows first — a free `from_path`, no redirect loop — hold when the write
    /// lands. The admin's post and page writes that take a new path hold it too, from their
    /// check that no administrator's (manual) redirect starts at that path until their path
    /// is written and their automatic redirects recorded, so a manual redirect and content
    /// can never both claim one path. A term create or update holds it the same way for
    /// the archive URLs it takes (a post save creating an inline tag included). Order: after [`hierarchy_lock`](Self::hierarchy_lock)
    /// and before [`taxonomy_lock`](Self::taxonomy_lock) (see there); the Redirects API
    /// holds it alone.
    pub redirect_lock: Arc<tokio::sync::Mutex<()>>,
    /// "Now" for served pages (`site.current_year`) and the admin's content writes: the
    /// `updated_at`/`created_at` stamps and whether a chosen publish date is in the future
    /// (Scheduled). The system clock unless set with
    /// [`with_scheduled_publisher`](Self::with_scheduled_publisher), which shares the
    /// publisher's clock so both agree on what is due.
    pub clock: Clock,
    /// Publishes Scheduled posts/pages at their time. The admin save arms (or
    /// disarms) an entry's schedule after storing it. `None` (e.g. tests that never
    /// schedule) refuses a save that would schedule, since nothing would fire it.
    pub publisher: Option<Arc<ScheduledPublisher>>,
    /// The theme trees loaded for previews (theme-editing design, section 4.3), shared by a
    /// preview page and its assets.
    pub theme_previews: crate::theme_preview::ThemePreviews,
    /// WordPress exports uploaded in the admin or over MCP, and the imports running on
    /// them ([`crate::import::jobs`]).
    pub imports: crate::import::jobs::ImportJobs,
    /// What the public form endpoint keeps between requests: its rate limiter, the proxies
    /// it believes and the delivery worker it wakes ([`crate::FormIntake`]).
    pub forms: crate::FormIntake,
}

impl AppState {
    /// Assemble the shared state from the injected ports + theme host. Island asset
    /// serving is off until [`with_islands_dir`](Self::with_islands_dir); custom
    /// blocks render as placeholders until [`with_custom_renderer`](Self::with_custom_renderer).
    pub fn new(store: Arc<dyn RhypeStore>, blobs: Arc<dyn BlobStore>, theme: ThemeHandle) -> Self {
        Self {
            media_variants: crate::media::MediaVariants::new(
                Arc::clone(&store),
                Arc::clone(&blobs),
            ),
            store,
            cache: PrerenderCache::new(Arc::clone(&blobs)),
            blobs,
            theme,
            local_themes: LocalThemesHandle::default(),
            settings: SettingsHandle::default(),
            authors: AuthorsHandle::default(),
            redirects: RedirectHandle::default(),
            media_aliases: MediaAliasHandle::default(),
            site_files: SiteFileHandle::default(),
            imported_links: ImportedLinksHandle::default(),
            menus: MenuHandle::default(),
            content_index: ContentIndexHandle::default(),
            search_index: SearchIndexHandle::default(),
            comment_counts: CommentCountsHandle::default(),
            taxonomies: TaxonomyHandle::default(),
            widgets: WidgetHandle::default(),
            islands_dir: None,
            custom: Arc::new(NoCustomBlocks),
            hooks: Arc::new(NoHooks),
            plugins: Arc::new(NoPlugins),
            admin: None,
            hierarchy_lock: Arc::new(tokio::sync::Mutex::new(())),
            menu_lock: Arc::new(tokio::sync::Mutex::new(())),
            taxonomy_lock: Arc::new(tokio::sync::Mutex::new(())),
            widget_lock: Arc::new(tokio::sync::Mutex::new(())),
            user_lock: Arc::new(tokio::sync::Mutex::new(())),
            comment_lock: Arc::new(tokio::sync::Mutex::new(())),
            redirect_lock: Arc::new(tokio::sync::Mutex::new(())),
            clock: Clock::system(),
            publisher: None,
            theme_previews: crate::theme_preview::ThemePreviews::default(),
            imports: crate::import::jobs::ImportJobs::default(),
            forms: crate::FormIntake::default(),
        }
    }

    /// Share the `ServeEngine`'s [`PrerenderCache`] (`ServeEngine::prerender_cache`), so the
    /// read path's cache writes are tagged by the regen loop that keeps the cache current.
    pub fn with_prerender_cache(mut self, cache: PrerenderCache) -> Self {
        self.cache = cache;
        self
    }

    /// Share the live [`SettingsHandle`] the public read path composes chrome from.
    /// The composition root creates ONE handle (seeded from the store) and gives
    /// the same handle to both this state and the `ServeEngine` regen loop, so a
    /// settings edit refreshed by the loop is immediately visible here.
    pub fn with_settings(mut self, settings: SettingsHandle) -> Self {
        self.settings = settings;
        self
    }

    /// Share the live [`AuthorsHandle`] the public read path resolves post bylines
    /// from. The composition root creates ONE handle (seeded from the store) and
    /// gives the same handle to both this state and the `ServeEngine` regen loop, so
    /// an author rename refreshed by the loop is immediately visible here.
    pub fn with_authors(mut self, authors: AuthorsHandle) -> Self {
        self.authors = authors;
        self
    }

    /// Share the live [`RedirectHandle`] the page fallback 301s a moved URL from. The
    /// composition root creates ONE handle (seeded from the store) and gives the same handle to
    /// both this state and the `ServeEngine` regen loop, so a rename's 301 reloaded by the loop
    /// is immediately visible here.
    pub fn with_redirects(mut self, redirects: RedirectHandle) -> Self {
        self.redirects = redirects;
        self
    }

    /// Share the live [`MediaAliasHandle`] the page fallback answers old media paths from:
    /// the same handle the `ServeEngine` regen loop keeps current.
    pub fn with_media_aliases(mut self, aliases: MediaAliasHandle) -> Self {
        self.media_aliases = aliases;
        self
    }

    /// Share the live [`SiteFileHandle`] the page fallback serves site files from: the same
    /// handle the `ServeEngine` regen loop keeps current.
    pub fn with_site_files(mut self, site_files: SiteFileHandle) -> Self {
        self.site_files = site_files;
        self
    }

    /// Share the live [`ImportedLinksHandle`] the page fallback answers WordPress ID links
    /// from: the same handle the `ServeEngine` regen loop keeps current.
    pub fn with_imported_links(mut self, links: ImportedLinksHandle) -> Self {
        self.imported_links = links;
        self
    }

    /// Share the live [`MenuHandle`] the public read path frames navigation from. The
    /// composition root creates ONE handle (seeded from the store) and gives the same handle to
    /// both this state and the `ServeEngine` regen loop, so a menu edit reloaded by the loop is
    /// immediately visible here.
    pub fn with_menus(mut self, menus: MenuHandle) -> Self {
        self.menus = menus;
        self
    }

    /// Share the live [`ContentIndexHandle`] the public read path resolves nav targets from.
    /// The composition root creates ONE handle (seeded from the store) and gives the same handle
    /// to both this state and the `ServeEngine` regen loop, so a page rename/publish reflected by
    /// the loop is immediately visible here.
    pub fn with_content_index(mut self, content_index: ContentIndexHandle) -> Self {
        self.content_index = content_index;
        self
    }

    /// Share the live [`SearchIndexHandle`] searches are answered from: the same handle the
    /// `ServeEngine` regen loop keeps current, like [`with_content_index`](Self::with_content_index).
    pub fn with_search_index(mut self, search_index: SearchIndexHandle) -> Self {
        self.search_index = search_index;
        self
    }

    /// Share the live [`CommentCountsHandle`] the public read path composes `comment_count`
    /// from: the same handle the `ServeEngine` regen loop seeds and keeps current.
    pub fn with_comment_counts(mut self, counts: CommentCountsHandle) -> Self {
        self.comment_counts = counts;
        self
    }

    /// Share the live [`TaxonomyHandle`] the public read path resolves term archives, chips,
    /// and nav targets from. The composition root creates ONE handle (seeded from the store)
    /// and gives the same handle to both this state and the `ServeEngine` regen loop, so a
    /// term/taxonomy change reloaded by the loop is immediately visible here.
    pub fn with_taxonomies(mut self, taxonomies: TaxonomyHandle) -> Self {
        self.taxonomies = taxonomies;
        self
    }

    /// Share the live [`WidgetHandle`] the public read path frames widget areas from — the
    /// same handle the `ServeEngine` regen loop rebuilds, like [`with_menus`](Self::with_menus).
    pub fn with_widgets(mut self, widgets: WidgetHandle) -> Self {
        self.widgets = widgets;
        self
    }

    /// One consistent set of the live chrome snapshots for a render, taken together so a
    /// page is framed from a single moment of every handle.
    pub fn chrome(&self) -> ChromeSnapshot {
        ChromeSnapshot {
            now: self.clock.now_millis(),
            settings: self.settings.current(),
            authors: self.authors.current(),
            menus: self.menus.current(),
            index: self.content_index.current(),
            comment_counts: self.comment_counts.current(),
            taxonomies: self.taxonomies.current(),
            widgets: self.widgets.current(),
            // Keyword search answers on every store; the store may also rank by meaning.
            features: Features {
                search: true,
                semantic_search: self.store.semantic_search(),
            },
        }
    }

    /// Keep the uploads archives of imports in `dir` while they are used, as unnamed
    /// temporary files: the folder of the media files, whose disk has room for them.
    pub fn with_import_spool_dir(mut self, dir: PathBuf) -> Self {
        self.imports = self.imports.with_spool_dir(dir);
        self
    }

    /// Serve the wasm island bundle from `dir` (the `dist/` output of
    /// `cargo xtask build-islands`) at `/_fp/islands`.
    pub fn with_islands_dir(mut self, dir: PathBuf) -> Self {
        self.islands_dir = Some(dir);
        self
    }

    /// Resolve plugin (`BlockKind::Custom`) blocks during render via `custom`
    /// (the `ferropress-plugin-host`).
    pub fn with_custom_renderer(mut self, custom: Arc<dyn CustomBlockRenderer>) -> Self {
        self.custom = custom;
        self
    }

    /// Run hooks (e.g. the `comment.create` moderation filter) through `hooks`
    /// (the `ferropress-plugin-host`).
    pub fn with_hook_dispatcher(mut self, hooks: Arc<dyn HookDispatcher>) -> Self {
        self.hooks = hooks;
        self
    }

    /// List plugins + fetch their config schemas through `plugins` (the
    /// `ferropress-plugin-host`), for the admin's plugin-config routes.
    pub fn with_plugin_catalog(mut self, plugins: Arc<dyn PluginCatalog>) -> Self {
        self.plugins = plugins;
        self
    }

    /// Enable the admin API + SPA with `admin` (signing key + bundle dir + cookie
    /// policy). Without this, `/admin*` is not routed at all.
    pub fn with_admin(mut self, admin: AdminConfig) -> Self {
        self.admin = Some(admin);
        self
    }

    /// Take form posts through `forms` (the operator's trusted proxies and the running
    /// delivery worker's waker).
    pub fn with_form_intake(mut self, forms: crate::FormIntake) -> Self {
        self.forms = forms;
        self
    }

    /// Arm scheduled publishes through `publisher`, and take its clock as the
    /// admin's "now".
    pub fn with_scheduled_publisher(mut self, publisher: Arc<ScheduledPublisher>) -> Self {
        self.clock = publisher.clock().clone();
        self.publisher = Some(publisher);
        self
    }
}
