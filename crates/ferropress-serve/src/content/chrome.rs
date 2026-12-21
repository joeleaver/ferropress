//! The live snapshots page chrome is composed from.

use super::*;
use crate::front_links::FrontLinks;
use crate::widgets::{WidgetBoard, WidgetCtx};

/// The optional public-site capabilities this server can actually provide, exposed to every
/// template as `features.*` so a theme offers only what works. A server fact (which store
/// adapter runs), not a setting: it is never cached into a page body.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Features {
    /// The site has search: the keyword results page at `/?s=…`, and the search island,
    /// which `/api/search` answers on every store (`docs/design/keyword-search.md`). True on
    /// every server; when `false` (a context built without a server, in tests) a theme must
    /// not mount `#fp-search` (or any `data-fp-island="search"`).
    pub search: bool,
    /// The search island's answers are semantic: the store answers vector search
    /// ([`RhypeStore::semantic_search`]). When `false` they are keyword matches.
    ///
    /// [`RhypeStore::semantic_search`]: ferropress_core::store::RhypeStore::semantic_search
    pub semantic_search: bool,
}

/// Everything a page's chrome is composed from at request time, borrowed from the live
/// handles' current snapshots: the site settings, author bylines, nav menus, the content
/// index menu targets resolve through, the taxonomy set, and the widget board. A cached
/// envelope holds only a page's theme-agnostic body; this is the rest.
#[derive(Clone, Copy)]
pub struct Chrome<'a> {
    /// The instant the page is served at (epoch millis): what `site.current_year` is read
    /// from. Taken per request like the rest, so a cached page never keeps an old year.
    pub now: i64,
    pub settings: &'a SiteSettings,
    pub authors: &'a AuthorDirectory,
    pub menus: &'a MenuSet,
    pub index: &'a ContentIndex,
    /// The approved-comment counts `comment_count` reads, composed live (see
    /// [`crate::comment_counts`]).
    pub comment_counts: &'a CommentCounts,
    pub taxonomies: &'a TaxonomySet,
    pub widgets: &'a WidgetBoard,
    pub features: Features,
}

impl Chrome<'_> {
    /// The live `site.*` fields.
    pub(super) fn site(&self) -> SiteCtx<'_> {
        SiteCtx::new(self.settings, self.now)
    }

    /// The address of the archive of the author `user`, to link a byline to
    /// ([`super::author_archive_url`]).
    pub(crate) fn author_url(&self, user: u64) -> Option<String> {
        super::author_archive_url(self.settings, self.authors, self.index, user)
    }

    /// The live nav menus on the page at `current_path` (`None` on a page that is no menu
    /// item's target). The static front page is linked at `/`, and current there.
    pub(super) fn nav(&self, current_path: Option<&str>) -> BTreeMap<String, Vec<MenuItemCtx>> {
        self.nav_under(current_path, None)
    }

    /// [`nav`](Self::nav) on a page that belongs to the site's posts: a post, a page of the
    /// post listing, an archive, search results or a 404, the pages WordPress marks the posts
    /// page's item on. That item is their [`current_parent`](MenuItemCtx::current_parent);
    /// with no live posts page, none is.
    pub(super) fn posts_nav(
        &self,
        current_path: Option<&str>,
    ) -> BTreeMap<String, Vec<MenuItemCtx>> {
        self.nav_under(current_path, self.posts_page().map(|p| p.href))
    }

    fn nav_under(
        &self,
        current_path: Option<&str>,
        parent_path: Option<&str>,
    ) -> BTreeMap<String, Vec<MenuItemCtx>> {
        self.menus.compose(
            self.index,
            self.taxonomies,
            self.settings.front_page_id,
            current_path,
            parent_path,
        )
    }

    /// Links to the static front page's own address in rendered HTML, sent to `/`
    /// ([`FrontLinks`]). `None` when the front page is the list of posts.
    pub(super) fn front_links(&self) -> Option<FrontLinks<'_>> {
        FrontLinks::of(self.index, self.settings)
    }

    /// The rendered widget areas for the theme's `widgets.<area>` loops.
    pub(super) fn widget_areas(&self) -> &BTreeMap<String, Vec<WidgetCtx>> {
        self.widgets.areas()
    }
}

/// Owned snapshots of the live chrome handles, taken once per request; [`chrome`]
/// borrows them as a [`Chrome`] for the render.
///
/// [`chrome`]: ChromeSnapshot::chrome
#[derive(Clone)]
pub struct ChromeSnapshot {
    pub now: i64,
    pub settings: Arc<SiteSettings>,
    pub authors: Arc<AuthorDirectory>,
    pub menus: Arc<MenuSet>,
    pub index: Arc<ContentIndex>,
    pub comment_counts: Arc<CommentCounts>,
    pub taxonomies: Arc<TaxonomySet>,
    pub widgets: Arc<WidgetBoard>,
    pub features: Features,
}

impl ChromeSnapshot {
    pub fn chrome(&self) -> Chrome<'_> {
        Chrome {
            now: self.now,
            settings: &self.settings,
            authors: &self.authors,
            menus: &self.menus,
            index: &self.index,
            comment_counts: &self.comment_counts,
            taxonomies: &self.taxonomies,
            widgets: &self.widgets,
            features: self.features,
        }
    }
}
