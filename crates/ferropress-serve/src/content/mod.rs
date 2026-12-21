//! Content resolution + on-demand SSR (Ferropress v1 serving path).
//!
//! Given a request *path*, this resolves the published entity behind it, renders
//! its block tree to HTML via [`ferropress_render`], and frames that body in page
//! chrome via [`ferropress_theme`], consuming **live** site settings.
//!
//! ## The cache holds an *envelope*, chrome is composed live
//!
//! The expensive, per-object work — block tree -> HTML plus the media `src`
//! rewrite — is cached as a [`CachedPage`] envelope (body + the object's own
//! metadata). The **chrome** (masthead title/tagline, robots meta, the dateline's
//! formatting) is composed at *request time* from the current [`SiteSettings`], so
//! a settings change is reflected on the next request with **no page
//! regeneration** — the serving model's "don't couple a global setting to every
//! cached page" guardrail. [`serve_path`] deserializes the envelope and composes;
//! the regen loop caches the envelope.
//!
//! ## Permalinks
//!
//! Published-only. A single-segment path `"/<slug>"` resolves a **published** `Post`
//! by slug first, then a top-level **published** `Page` by its materialized `path`. A
//! **nested** path `"/parent/child"` resolves a published `Page` by its full `path`
//! (posts are always flat). The site root `"/"` (empty key) is the cached front page —
//! a static page or the post galley (see [`serve_front`](serve::serve_front) / [`build_front`]).
//!
//! ## No block -> HTML logic here
//!
//! This module never inspects `BlockKind` or emits markup for a block: the one
//! and only block dispatch lives in `ferropress-render` (the one-shared-renderer
//! invariant). Here we only orchestrate store lookup -> `render` -> theme.

use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Arc, LazyLock};

use crate::cache::RenderTicket;
use ferropress_core::error::CoreError;
use ferropress_core::query::Edge;
use ferropress_core::store::RhypeStore;
use ferropress_core::value::{ObjectId, TypeName, Value};
use ferropress_core::{
    BlockTree, Compare, FilterSpec, MEDIA_TYPE, Object, PAGE_TYPE, POST_TYPE, Seo, Status,
    TERM_TYPE, encode_path, is_media_token, media_srcset, media_url, variant_source,
};
use ferropress_render::{
    CustomBlockRenderer, EmbedFrames, EmbeddedForm, Embeds, RenderMode, Typography, render_embeds,
};
use ferropress_render_form::SiteSettings;
use ferropress_theme::{ThemeEngine, ThemeError};
use serde::{Deserialize, Serialize};

use crate::authors::AuthorDirectory;
use crate::comment_counts::CommentCounts;
use crate::content_index::{ContentEntry, ContentIndex, PostNeighbours};
use crate::datefmt;
use crate::menus::{MenuItemCtx, MenuSet};
use crate::page_templates::template_name_for;
use crate::taxonomies::TaxonomySet;
use crate::templates::HOME_TEMPLATE;
use crate::{archive_cache_key, cache_key, home_page_cache_key};
use ferropress_core::ports::BlobKey;

mod author_archive;
mod body;
mod build;
mod chrome;
mod compose;
mod context;
#[cfg(test)]
mod context_doc;
mod date_archive;
mod envelope;
mod form_result;
mod galley;
mod lookup;
mod media_sizes;
mod not_found;
mod recent;
mod search_links;
mod search_page;
mod serve;
mod summary;

// The submodules share one namespace: each sees the others' items through `use super::*`.
pub(crate) use self::body::*;
pub(crate) use self::build::*;
use self::compose::*;
use self::context::*;
pub(crate) use self::context::{
    sample_author_archive, sample_chip, sample_date_archive, sample_term_archive,
};
pub(crate) use self::envelope::*;
pub(crate) use self::galley::ListingAt;
use self::galley::PostsPageCtx;
use self::galley::compose_galley;
pub use self::galley::{PostsPage, root_listing_moved_to};
pub(crate) use self::lookup::*;
use self::media_sizes::MediaSizes;
pub(crate) use self::recent::RecentPostsSource;
#[cfg(test)]
pub(crate) use self::recent::{CachedRecentPosts, recent_posts_cache_key};
pub(crate) use self::summary::*;

pub(crate) use self::author_archive::{
    AuthorTarget, author_archive_target, author_href, author_posts, author_reaches_page,
    author_shadowed,
};
pub use self::author_archive::{author_archive_url, is_author_archive};
pub use self::chrome::{Chrome, ChromeSnapshot, Features};
pub use self::compose::render_preview;
pub(crate) use self::date_archive::DatePeriod;
pub use self::date_archive::is_date_archive;
pub use self::form_result::{FormResult, FormResultStatus, render_form_result};
pub(crate) use self::form_result::{form_result_fallback, render_theme_form_result};
pub use self::lookup::{published_page_by_id, resolve_published_entity};
pub use self::not_found::escape_html;
pub use self::not_found::{NOT_FOUND_TITLE, render_not_found, status_page};
pub(crate) use self::not_found::{not_found_fallback, render_theme_not_found};
#[cfg(test)]
pub(crate) use self::search_links::page_hits;
pub use self::search_page::{
    ResultLinks, SEARCH_PAGE_PARAM, SEARCH_PARAM, SearchPage, render_search, search_href,
    search_page_count, search_per_page, search_title,
};
pub(crate) use self::search_page::{render_theme_search, search_fallback};
pub use self::serve::serve_path;

/// What core shows in place of a blank entry title where the title is a link's only text (a
/// widget's list, a comment's target in the comments feed), as WordPress does: a link with no
/// text has nothing to see, click or announce. Themes get the title as stored, blank or not.
pub const NO_TITLE: &str = "(no title)";

/// `title`, or [`NO_TITLE`] when it is blank.
pub fn title_or_placeholder(title: &str) -> &str {
    if title.trim().is_empty() {
        NO_TITLE
    } else {
        title
    }
}

/// Build a [`ThemeEngine`] for the **default** theme (the built-in letterpress "Composing
/// Room" — `appearance.theme`'s default) from a builtin-only registry. The integration tests
/// and any pre-settings boot use this; the composition root instead builds the registry from
/// the themes dir ([`ThemeRegistry::load_dir`](crate::ThemeRegistry::load_dir)) and the theme
/// named by the live `appearance.theme` setting. Kept as the zero-arg constructor so every test
/// that just wants "a theme" gets the built-in one.
pub fn default_theme() -> Result<ThemeEngine, ThemeError> {
    crate::themes::ThemeRegistry::builtin().build(ferropress_render_form::DEFAULT_THEME)
}

/// A [`ThemeHandle`](crate::ThemeHandle) over a builtin-only registry — the test / pre-settings
/// seam paralleling [`default_theme`]. The composition root instead builds the registry from the
/// themes dir ([`ThemeRegistry::load_dir`](crate::ThemeRegistry::load_dir)) and seeds the handle
/// with the theme named by the live `appearance.theme` setting. There is deliberately no
/// `impl Default for ThemeHandle`: building a theme is fallible, so the constructor stays honest
/// (a `Result`) rather than papering over a parse failure with a panic in `Default`.
pub fn default_theme_handle() -> Result<crate::themes::ThemeHandle, ThemeError> {
    crate::themes::ThemeHandle::new(
        crate::themes::ThemeRegistry::builtin(),
        ferropress_render_form::DEFAULT_THEME,
    )
}

/// Why a page could not be rendered: the site's content (a store, parse or lookup fault) or the
/// theme (a template error or a render-budget refusal). The theme's error is kept whole, so a
/// caller that reports on the theme — the theme-editing gate — can name the template, the line
/// and whether the render budget refused it.
#[derive(Debug)]
pub enum ResolveError {
    /// The content side failed: the store, a stored value, or a lookup.
    Content(CoreError),
    /// The theme failed to render the page.
    Theme(ThemeError),
}

impl ResolveError {
    /// This failure as a [`CoreError`], for callers whose error type carries one; a theme
    /// failure becomes [`CoreError::Render`] with the theme error's message.
    pub fn into_core(self) -> CoreError {
        match self {
            Self::Content(e) => e,
            Self::Theme(e) => CoreError::Render(e.to_string()),
        }
    }
}

impl std::fmt::Display for ResolveError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Content(e) => e.fmt(f),
            Self::Theme(e) => write!(f, "theme render failed: {e}"),
        }
    }
}

impl std::error::Error for ResolveError {}

impl From<CoreError> for ResolveError {
    fn from(e: CoreError) -> Self {
        Self::Content(e)
    }
}

impl From<ThemeError> for ResolveError {
    fn from(e: ThemeError) -> Self {
        Self::Theme(e)
    }
}

/// Outcome of resolving a request path to a fully rendered HTML document.
///
/// The HTTP layer maps these to status codes (`Found` -> 200, `NotFound` -> 404,
/// `Error` -> 500). `Error` carries the underlying [`ResolveError`] *for logging
/// only* — the HTTP layer logs it and returns a generic 500 body, never leaking
/// internals to the client.
#[derive(Debug)]
pub enum Resolved {
    /// A published entity was found and rendered; the `String` is the final
    /// HTML document (body + chrome).
    Found(String),
    /// No published Post or Page matched the path's slug.
    NotFound,
    /// A backend / parse / render fault occurred. The message is for the server
    /// log; it must not be returned to the client.
    Error(ResolveError),
}

/// Derive the lookup **path key** from a request path.
///
/// Strips a single leading `'/'` and any trailing `'/'`; the remainder is the key.
/// `"/"` (the site root) yields an empty key, which the read paths route to the
/// front-page galley. A single segment (`"about"`) keys a Post slug or a top-level
/// Page path; a nested key (`"about/team"`) keys a nested Page's materialized `path`
/// (see [`resolve_published_entity`]).
pub fn slug_from_path(path: &str) -> &str {
    path.trim_start_matches('/').trim_end_matches('/')
}

/// Parse a trimmed path key's trailing STRUCTURAL `/page/{n}` pagination suffix, if any:
/// `("category/fiction/page/3", 3)` on a match. Only `n >= 2` counts as a suffix — `n == 0`
/// (non-numeric or zero) and `n == 1` both return `None`, so `/page/1` is never claimed here
/// (its 301-to-bare is a SEPARATE, HTTP-layer rule; claiming it here would 200 it instead).
///
/// `n_str` must be the CANONICAL decimal spelling of `n` (`n_str == n.to_string()`) — a
/// non-canonical spelling (`"02"`, `"+2"`, `"0000002"`) is rejected entirely (returns `None`,
/// falling through to the ordinary permalink lookup, which then 404s) rather than silently
/// normalized to `n` and served as a 200 duplicate of the canonical URL. Every page has
/// exactly ONE canonical spelling; this is the enforcement point for `n >= 2` (the `/page/1`
/// HTTP-layer rule enforces it separately for `n == 1` via an exact literal match).
///
/// This is a SYNTACTIC parse only — claim-only-on-resolve is the CALLER's job. `base` (the
/// part before `/page/{n}`) may be empty (`"page/3"` → home page 3) or non-empty
/// (`"category/fiction/page/3"` → `base = "category/fiction"`), and the caller must still
/// check whether `base` actually resolves (empty ⇒ home; else [`TaxonomySet::resolve_archive_path`])
/// before treating this as a paginated hit — otherwise a real nested Page whose OWN path
/// happens to end in two segments that parse this way (`docs/page/3`, an actual Page at that
/// exact materialized path) would be wrongly shadowed. When `base` doesn't resolve, the caller
/// falls through with the ORIGINAL, un-stripped path — this function has no side effect on
/// that decision.
pub fn strip_page_suffix(term_path: &str) -> Option<(&str, usize)> {
    let (rest, n_str) = term_path.rsplit_once('/')?;
    let n: usize = n_str.parse().ok()?;
    if n_str != n.to_string() {
        return None;
    }
    if n < 2 {
        return None;
    }
    if rest == "page" {
        Some(("", n))
    } else {
        rest.strip_suffix("/page").map(|base| (base, n))
    }
}

/// Resolve one term-archive PAGE **uncached** — the [`resolve_path`] twin of [`serve_archive`].
/// `Ok(None)` from [`build_archive`] (an out-of-range page) maps to [`Resolved::NotFound`],
/// exactly like an unresolvable permalink.
#[allow(clippy::too_many_arguments)]
pub(super) async fn resolve_archive_page(
    store: &Arc<dyn RhypeStore>,
    theme: &ThemeEngine,
    custom: &dyn CustomBlockRenderer,
    chrome: &Chrome<'_>,
    term_id: u64,
    page: usize,
) -> Resolved {
    match build_archive(
        store,
        custom,
        chrome.taxonomies,
        chrome.settings,
        term_id,
        page,
    )
    .await
    {
        Ok(Some(archive)) => match compose_archive(theme, chrome, &archive).await {
            Ok(html) => Resolved::Found(html),
            Err(e) => Resolved::Error(e),
        },
        Ok(None) => Resolved::NotFound,
        Err(e) => Resolved::Error(e.into()),
    }
}

/// Resolve a request path to a rendered HTML document (v1 SSR-on-demand, uncached).
///
/// The site root renders the front-page galley; any other path resolves the
/// published `Post` then `Page` behind its slug, builds the [`CachedPage`]
/// envelope, and composes chrome around it. The cache-first hot path is
/// [`serve_path`]; this is the uncached form used by tests + `resolve` callers.
#[allow(clippy::too_many_arguments)]
pub async fn resolve_path(
    store: &Arc<dyn RhypeStore>,
    theme: &ThemeEngine,
    custom: &dyn CustomBlockRenderer,
    chrome: &Chrome<'_>,
    path: &str,
) -> Resolved {
    let term_path = slug_from_path(path);
    if term_path.is_empty() {
        return front_page(store, theme, custom, chrome, ListingAt::Root, 1).await;
    }

    // A structural `/page/{n}` suffix, claim-only-on-resolve: only consumed when the stripped
    // base actually resolves (empty -> home, else an archive chain) — otherwise fall through
    // with the FULL original path/term_path below (covers a real nested Page whose own path
    // happens to end `.../page/{n}`, e.g. `docs/page/3`).
    if let Some((base, page)) = strip_page_suffix(term_path) {
        if base.is_empty() {
            return front_page(store, theme, custom, chrome, ListingAt::Root, page).await;
        }
        if let Some(term_id) = chrome.taxonomies.resolve_archive_path(base) {
            return resolve_archive_page(store, theme, custom, chrome, term_id, page).await;
        }
        if chrome.posts_page_at(base).is_some() {
            return front_page(store, theme, custom, chrome, ListingAt::PostsPage, page).await;
        }
    }

    // Claim-only-on-resolve, mirroring `serve_path`'s archive branch (kept in parity here too,
    // even though `resolve_path` has no production caller today — the uncached form must
    // resolve the SAME set of paths the cache-first hot path does, or the two would silently
    // diverge on what "this path exists" means). A bare taxonomy key (`/category`, no chain)
    // does not resolve, so it falls through untouched to the ordinary permalink flow below.
    if let Some(term_id) = chrome.taxonomies.resolve_archive_path(term_path) {
        return resolve_archive_page(store, theme, custom, chrome, term_id, 1).await;
    }
    // The posts page's path is the post listing, never the page as a single (same precedence
    // as `serve_path`).
    if chrome.posts_page_at(term_path).is_some() {
        return front_page(store, theme, custom, chrome, ListingAt::PostsPage, 1).await;
    }

    match build_page(store, custom, Bake::of(chrome.settings), path).await {
        Ok(Some(page)) => match compose_single(
            theme,
            chrome,
            &page,
            false,
            None,
            Some(path),
            RecentPostsSource::uncached(store, custom),
        )
        .await
        {
            Ok(html) => Resolved::Found(html),
            Err(e) => Resolved::Error(e),
        },
        // Last, a date or author archive — the same precedence as `serve_path`.
        Ok(None) => {
            if let Some((period, page)) =
                date_archive::date_archive_target(chrome.settings, term_path)
            {
                return date_archive::resolve_date_archive(
                    store, theme, custom, chrome, period, page,
                )
                .await;
            }
            match author_archive_target(chrome.settings, chrome.authors, term_path) {
                Some(target) => {
                    author_archive::resolve_author_archive(store, theme, custom, chrome, &target)
                        .await
                }
                None => Resolved::NotFound,
            }
        }
        Err(e) => Resolved::Error(e.into()),
    }
}
