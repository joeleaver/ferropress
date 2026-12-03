//! The template contexts the compose step hands the theme.

use super::*;

/// The live site chrome the templates read (`site.*`). Derived from the current
/// [`SiteSettings`] on every render.
#[derive(Serialize)]
pub(super) struct SiteCtx<'a> {
    pub(super) title: &'a str,
    pub(super) tagline: &'a str,
    pub(super) url: &'a str,
    /// The site logo's `/media/{uuid}` URL, if one is set — the masthead shows it in
    /// place of the text title. Resolved live from the settings snapshot.
    pub(super) logo: Option<&'a str>,
    /// `true` when search-engine indexing is off → the chrome emits a `noindex`
    /// robots meta.
    pub(super) noindex: bool,
}

impl<'a> From<&'a SiteSettings> for SiteCtx<'a> {
    fn from(s: &'a SiteSettings) -> Self {
        SiteCtx {
            title: s.title_or_default(),
            tagline: &s.tagline,
            url: &s.url,
            logo: s.logo_url.as_deref(),
            noindex: !s.search_engine_visible,
        }
    }
}

/// The context for the single-page template.
#[derive(Serialize)]
pub(super) struct SingleCtx<'a> {
    pub(super) page_title: String,
    pub(super) page_description: Option<&'a str>,
    pub(super) canonical: Option<&'a str>,
    pub(super) site: SiteCtx<'a>,
    pub(super) is_home: bool,
    /// `Some(status label)` on the authenticated draft preview → the chrome shows the
    /// preview banner and the comments island is suppressed; `None` on public renders.
    pub(super) preview_status: Option<&'a str>,
    /// The composed nav menus, keyed by theme location (`"primary"`, `"footer"`, …). A
    /// sibling field, NOT folded into [`SiteCtx`] (which stays a pure `SiteSettings`
    /// projection). The theme loops the location(s) it declares, falling back to its default
    /// chrome for any location absent from this map. See [`MenuSet::compose`].
    pub(super) nav: BTreeMap<String, Vec<MenuItemCtx>>,
    /// The rendered widget areas, keyed by area (`"sidebar"`, `"footer"`, …). The theme
    /// loops the areas it declares; an area with nothing to show is absent. See
    /// [`crate::WidgetBoard`].
    pub(super) widgets: &'a BTreeMap<String, Vec<crate::widgets::WidgetCtx>>,
    pub(super) title: &'a str,
    pub(super) dateline: Option<String>,
    pub(super) kicker: Option<&'a str>,
    pub(super) author: Option<&'a str>,
    pub(super) author_initials: String,
    pub(super) featured_image: Option<&'a str>,
    /// This entry's term chips, resolved live (see [`resolve_chips`]) — direct assignments
    /// only, name-sorted for a deterministic display order.
    pub(super) terms: Vec<TermChipCtx>,
    pub(super) body: &'a str,
}

/// The context for the front-page galley template — ALSO reused, unchanged shape, for a term
/// archive listing (`compose_archive`): the same eyebrow + `<ol>` of rows, with `archive: Some`
/// swapping the eyebrow for the archive heading (name/description/count) instead of the
/// site-wide "Latest …" line. `is_home` is `true` only for the actual site root; an archive is
/// `false` (it is never the front page).
#[derive(Serialize)]
pub(super) struct HomeCtx<'a> {
    pub(super) page_title: String,
    /// Owned (not `&'a str`, unlike [`SingleCtx::page_description`]): an archive's description
    /// is a `String` resolved live from the [`TaxonomySet`] snapshot inside `compose_archive`'s
    /// own stack frame, not borrowed from a longer-lived caller argument.
    pub(super) page_description: Option<String>,
    /// This page's own self-URL (`settings.url` + its own href). `None` on home page 1 (which
    /// has no canonical target of its own today); an archive sets it from page 1 on (D1), home
    /// only from page 2 on. Never points at a DIFFERENT page — a paginated page is canonical
    /// to itself, not to page 1. (An archive whose term id the live `TaxonomySet` can no
    /// longer resolve — the narrow `compose_archive` degrade window — also gets `None` here;
    /// see its doc comment.) Built the same way [`SingleCtx::canonical`] is — a
    /// `<link rel="canonical">` the base chrome emits when set.
    pub(super) canonical: Option<String>,
    pub(super) site: SiteCtx<'a>,
    pub(super) is_home: bool,
    /// Always `None` — neither the front page nor an archive is ever previewed; declared so
    /// the shared base chrome's `preview_status` reference resolves without relying on
    /// lenient-undefined.
    pub(super) preview_status: Option<&'a str>,
    /// The composed nav menus, keyed by theme location — the front-page/archive twin of
    /// [`SingleCtx::nav`], so the shared base chrome's `menus.*` loops resolve identically on
    /// every listing shape.
    pub(super) nav: BTreeMap<String, Vec<MenuItemCtx>>,
    /// The rendered widget areas, keyed by area (`"sidebar"`, `"footer"`, …). The theme
    /// loops the areas it declares; an area with nothing to show is absent. See
    /// [`crate::WidgetBoard`].
    pub(super) widgets: &'a BTreeMap<String, Vec<crate::widgets::WidgetCtx>>,
    /// `Some` only when this is a term-archive listing — the theme conditionalizes its eyebrow
    /// on this field (`{% if archive %}` the heading, `{% else %}` the site-wide "Latest …").
    pub(super) archive: Option<ArchiveCtx>,
    /// The pagination control, `None` when the whole listing fits on one page — the theme
    /// conditionalizes its `<nav>` pager on this field.
    pub(super) pager: Option<PagerCtx>,
    pub(super) posts: Vec<PostSummary>,
}

/// The term-archive heading: name + description + the FULL rolled-up post count (before
/// pagination slicing). Resolved LIVE from the current [`TaxonomySet`] at compose time — the
/// envelope bakes only `term_id` (see [`CachedTermArchive`]), so a rename/re-parent needs no
/// regeneration.
#[derive(Serialize)]
pub(super) struct ArchiveCtx {
    pub(super) name: String,
    pub(super) description: Option<String>,
    pub(super) total: usize,
}

/// One row in the front-page galley OR a term-archive listing (`compose_front` / `compose_archive`).
#[derive(Serialize)]
pub(super) struct PostSummary {
    pub(super) title: String,
    pub(super) url: String,
    pub(super) excerpt: String,
    pub(super) dateline: Option<String>,
    pub(super) author: Option<String>,
    /// This row's term chips — the galley twin of [`SingleCtx::terms`].
    pub(super) terms: Vec<TermChipCtx>,
}

/// One resolved term chip: display name + canonical archive href. Both fields are resolved
/// LIVE from the current [`TaxonomySet`] at compose time (see [`resolve_chips`]) — the
/// envelope bakes only the term *id*, so a term rename or re-parent is reflected on the next
/// request with no page regeneration, the same discipline as the byline name.
#[derive(Serialize)]
pub(super) struct TermChipCtx {
    pub(super) name: String,
    pub(super) href: String,
}

/// Resolve baked `term_ids` to their live chips — direct assignments only, never rolled up
/// to ancestors. An id the current [`TaxonomySet`] can't resolve (a deleted term whose cache
/// eviction hasn't landed yet, or corrupt data) is silently dropped: a chip list degrades, it
/// never breaks the page. Sorted case-folded name ascending (id tiebreak) for a DETERMINISTIC
/// display order regardless of the store's (unordered) link order — the same discipline
/// [`TaxonomySet`]'s own per-taxonomy listing order uses.
pub(super) fn resolve_chips(taxonomies: &TaxonomySet, term_ids: &[u64]) -> Vec<TermChipCtx> {
    let mut resolved: Vec<(u64, TermChipCtx)> = term_ids
        .iter()
        .filter_map(|&id| {
            let name = taxonomies.term(id)?.name.clone();
            let href = taxonomies.archive_href(id)?;
            Some((id, TermChipCtx { name, href }))
        })
        .collect();
    resolved.sort_by(|(a_id, a), (b_id, b)| {
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then(a_id.cmp(b_id))
    });
    resolved.into_iter().map(|(_, chip)| chip).collect()
}
