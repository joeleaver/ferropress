//! The post listing (the galley) and where it lives: the site root, or the posts page.
//!
//! WordPress's `page_for_posts`, here `reading.page_for_posts` (projected as
//! [`SiteSettings::posts_page_id`]): beside a static front page, the posts page's path serves
//! the post listing (`home.html`) and its `/page/{n}` pages, and the page itself is never
//! rendered as a single there. The page is resolved LIVE through the [`ContentIndex`], the same
//! published-only id → href map nav menus use, so a rename, a re-parent, an unpublish or a
//! delete of the page, and any change of the setting, moves the listing on the next request
//! with no regeneration: the cached listing pages hold rows, never the address they are served
//! at ([`ListingAt::cache_key`]).

use super::*;

/// Where a listing request is being served: the two homes the post listing can have.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ListingAt {
    /// The site root `/` and its `/page/{n}`: the front page, a static page or the galley.
    Root,
    /// The posts page's own path and its `/page/{n}`: always the galley.
    PostsPage,
}

impl ListingAt {
    /// The prerender-cache key of listing page `page` (1-based) served here. The root's page 1
    /// is `/`'s own key (it may hold the static front page); every galley page beyond it, and
    /// every page of the posts page's listing, is a key under the home-pagination subtree,
    /// which every change that can reshape the galley evicts. The posts page's pages have keys
    /// of their own there (never the root's page-`n` key, which a static-front root must not
    /// serve), and the address they are served at is composed live, never baked.
    pub(crate) fn cache_key(self, page: usize) -> BlobKey {
        match self {
            ListingAt::Root if page <= 1 => cache_key("/"),
            ListingAt::Root => home_page_cache_key(page),
            ListingAt::PostsPage => crate::posts_listing_cache_key(page),
        }
    }

    /// Build listing page `page`'s envelope for this place: [`build_front`] at the root (a
    /// static page or a galley slice), always a galley slice at the posts page. `Ok(None)` is
    /// a page that does not exist (out of range, or `page >= 2` on a static front).
    pub(crate) async fn build(
        self,
        store: &Arc<dyn RhypeStore>,
        custom: &dyn CustomBlockRenderer,
        settings: &SiteSettings,
        page: usize,
    ) -> Result<Option<CachedFront>, CoreError> {
        match self {
            ListingAt::Root => build_front(store, custom, settings, page).await,
            ListingAt::PostsPage => Ok(build_galley(store, custom, settings, page)
                .await?
                .map(|(rows, total)| CachedFront::Galley { rows, total, page })),
        }
    }
}

/// The posts page as the read path sees it right now: configured
/// ([`SiteSettings::posts_page_id`]) AND published (in the live [`ContentIndex`]).
#[derive(Clone, Copy, Debug)]
pub struct PostsPage<'a> {
    /// The page's object id.
    pub id: u64,
    /// Its public href, decoded, with one leading `/` (`"/blog"`, `"/news/blog"`).
    pub href: &'a str,
    /// Its current title.
    pub title: &'a str,
}

impl PostsPage<'_> {
    /// The href without its leading `/`: the trimmed form request paths are matched in
    /// ([`slug_from_path`]).
    pub fn path(&self) -> &str {
        self.href.trim_start_matches('/')
    }

    /// Href of listing page `page` here: the bare href for page 1, `{href}/page/{n}` beyond.
    pub fn page_href(&self, page: usize) -> String {
        listing_href(self.href, page)
    }
}

impl<'a> Chrome<'a> {
    /// The posts page, when the site has one that is live: `None` when none is configured
    /// (or the homepage shows the latest posts, which turns it off), or the configured page is
    /// unpublished, trashed or deleted. Then the post listing has no address of its own.
    pub fn posts_page(&self) -> Option<PostsPage<'a>> {
        let id = self.settings.posts_page_id?;
        let entry = self.index.page(id)?;
        Some(PostsPage {
            id,
            href: &entry.href,
            title: &entry.title,
        })
    }

    /// The posts page whose own path (trimmed, as [`slug_from_path`] yields it) is `path`.
    pub fn posts_page_at(&self, path: &str) -> Option<PostsPage<'a>> {
        self.posts_page().filter(|p| p.path() == path)
    }
}

/// Where a request for the root's listing page `page` (`/page/{n}`, `n >= 2`) must go instead:
/// the same page of the posts page's listing, when the site has a live posts page (which it
/// only has while "Your homepage displays" is a static page, whether or not a homepage page is
/// picked and published: the root then shows the fallback galley, whose pager and canonical
/// URL point at the posts page too). WordPress serves the post listing only at the posts page in
/// that configuration, so an old `/page/{n}` link (from before the front page was static, or
/// from an imported site) is sent where its listing now lives. `None` otherwise: the root
/// serves its own pages (the galley front), or `/page/{n}` stays a 404 (a static front page
/// with no posts page never paginates).
///
/// The returned path is decoded; the caller percent-encodes it for a `Location`.
pub fn root_listing_moved_to(chrome: &Chrome<'_>, page: usize) -> Option<String> {
    if page < 2 {
        return None;
    }
    chrome.posts_page().map(|p| p.page_href(page))
}

/// Href of listing page `page` under `base` (a decoded href, `/` for the root).
fn listing_href(base: &str, page: usize) -> String {
    match (base, page) {
        (base, 0 | 1) => base.to_owned(),
        ("/", page) => format!("/page/{page}"),
        (base, page) => format!("{base}/page/{page}"),
    }
}

/// The posts page as the listing's theme context sees it: `posts_page.title` and
/// `posts_page.url`, so a theme can head the listing with the page's title ("Blog").
#[derive(Serialize)]
pub(super) struct PostsPageCtx {
    /// The page's current title.
    pub(super) title: String,
    /// Its URL (percent-encoded, root-relative): the listing's page 1.
    pub(super) url: String,
}

/// Compose one page of the post listing ([`CachedFront::Galley`]) served `at` a place, live:
/// datelines, bylines and chips from the current settings, author directory and taxonomy set;
/// the pager from the baked `total` and the live `posts_per_page`.
///
/// While the site has a live posts page, the listing's own address is the posts page's, even
/// when the root also shows the galley (a static front page that is unset or unpublished
/// falls back to it): the canonical URL and the pager point at the posts page, and the theme
/// gets `posts_page`. Otherwise it is the root's. `is_home` holds only at the root's page 1.
pub(super) async fn compose_galley(
    theme: &ThemeEngine,
    chrome: &Chrome<'_>,
    rows: &[CachedHomePost],
    total: usize,
    page: usize,
    at: ListingAt,
) -> Result<String, ResolveError> {
    let posts_page = chrome.posts_page();
    let base = posts_page.map_or("/", |p| p.href);
    // This page's own path (EXACT-match aria_current: page 2+ is NOT current at its base), as
    // requested: the root's page 1 is `/` even while the listing's address is the posts page.
    let current_path = match at {
        ListingAt::Root if page <= 1 => "/".to_owned(),
        ListingAt::Root => listing_href("/", page),
        ListingAt::PostsPage => listing_href(base, page),
    };
    let heading = posts_page.map_or("", |p| p.title);
    let shown_heading = typography(chrome.settings).text(heading);
    let mut page_title = page_title(&shown_heading, chrome.settings);
    if page > 1 {
        page_title = format!("{page_title} — Page {page}");
    }
    // Self-URL canonical on every page (page 2+ is canonical to itself, never page 1), at the
    // listing's own address. Decoded until here; the URL is encoded.
    let canonical = Some(crate::site_url::abs_url(
        crate::site_url::site_base(chrome.settings),
        &encode_path(&listing_href(base, page)),
    ));
    let description =
        (!chrome.settings.tagline.trim().is_empty()).then(|| chrome.settings.tagline.clone());
    let meta = MetaCtx::new(
        chrome.settings,
        heading,
        description.as_deref(),
        false,
        canonical.as_deref(),
        None,
    );
    let pager = build_pager(page, total, chrome.settings.posts_per_page, base, |n| {
        listing_href(base, n)
    });

    let ctx = HomeCtx {
        page_title,
        page_description: description,
        canonical,
        meta,
        site: SiteCtx::from(chrome.settings),
        // Only the ACTUAL site root counts as home for the theme's own fallback "Front page"
        // link (which points at "/") — the EXACT-match discipline aria_current uses elsewhere.
        is_home: at == ListingAt::Root && page == 1,
        preview_status: None,
        nav: chrome
            .menus
            .compose(chrome.index, chrome.taxonomies, Some(&current_path)),
        features: chrome.features,
        widgets: chrome.widget_areas(),
        archive: None,
        posts_page: posts_page.map(|p| PostsPageCtx {
            title: shown_heading.clone(),
            url: encode_path(p.href),
        }),
        pager,
        posts: post_summaries(theme, chrome, rows),
        total,
    };

    theme
        .render_async(HOME_TEMPLATE, &ctx)
        .await
        .map_err(ResolveError::Theme)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn listing_hrefs_have_no_page_one_suffix_and_no_double_slash() {
        assert_eq!(listing_href("/", 1), "/");
        assert_eq!(listing_href("/", 3), "/page/3");
        assert_eq!(listing_href("/blog", 1), "/blog");
        assert_eq!(listing_href("/news/blog", 2), "/news/blog/page/2");
    }
}
