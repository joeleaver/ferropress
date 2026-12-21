//! The template contexts the compose step hands the theme.

use super::*;

/// The live site chrome the templates read (`site.*`). Derived from the current
/// [`SiteSettings`] and the clock on every render.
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
    /// The year it is now in the site's timezone, for a copyright line.
    pub(super) current_year: i32,
}

impl<'a> SiteCtx<'a> {
    /// The fields for a page served at `now` (epoch millis).
    pub(super) fn new(s: &'a SiteSettings, now: i64) -> Self {
        SiteCtx {
            title: s.title_or_default(),
            tagline: &s.tagline,
            url: &s.url,
            logo: s.logo_url.as_deref(),
            noindex: !s.search_engine_visible,
            current_year: datefmt::local_date(now, &s.timezone).year(),
        }
    }
}

/// The context for the single-page template.
#[derive(Serialize)]
pub(super) struct SingleCtx<'a> {
    pub(super) page_title: String,
    /// The `<meta name="description">`: the SEO description, else the excerpt, else the body's
    /// auto-summary (see [`meta_description`]).
    pub(super) page_description: Option<&'a str>,
    /// The `<link rel="canonical">`: the stored SEO canonical override, else this page's own
    /// URL against "Site address" (root-relative when that is unset — see
    /// [`crate::site_url`]). The static front page's own permalink is canonical to `/`.
    /// `None` on the draft preview, which has no public URL.
    pub(super) canonical: Option<String>,
    /// The share-card (Open Graph / Twitter) fields — see [`MetaCtx`].
    pub(super) meta: MetaCtx,
    pub(super) site: SiteCtx<'a>,
    pub(super) is_home: bool,
    /// `Some(status label)` on the authenticated draft preview → the chrome shows the
    /// preview banner and the comments island is suppressed; `None` on public renders.
    pub(super) preview_status: Option<&'a str>,
    /// The composed nav menus, keyed by theme location (`"primary"`, `"footer"`, …). A
    /// sibling field, NOT folded into [`SiteCtx`] (which holds site-wide
    /// facts only). The theme loops the location(s) it declares, falling back to its default
    /// chrome for any location absent from this map. See [`MenuSet::compose`].
    pub(super) nav: BTreeMap<String, Vec<MenuItemCtx>>,
    /// What the server can offer beyond static pages (`features.search`), see [`Features`].
    pub(super) features: Features,
    /// The rendered widget areas, keyed by area (`"sidebar"`, `"footer"`, …). The theme
    /// loops the areas it declares; an area with nothing to show is absent. See
    /// [`crate::WidgetBoard`].
    pub(super) widgets: &'a BTreeMap<String, Vec<crate::widgets::WidgetCtx>>,
    pub(super) title: &'a str,
    pub(super) dateline: Option<String>,
    pub(super) kicker: Option<&'a str>,
    pub(super) author: Option<&'a str>,
    /// The author's archive (`/author/<slug>`, percent-encoded), the byline's link: `None`
    /// on a page, with author archives off, and for an author with no published posts.
    pub(super) author_url: Option<String>,
    pub(super) author_initials: String,
    /// The featured image's URL (`/media/{uuid}`), the hero's `src`, if set.
    pub(super) featured_image: Option<&'a str>,
    /// Its responsive `srcset` (variants and original), if it has variants. A theme lists it
    /// with a `sizes` saying how wide it shows the image.
    pub(super) featured_image_srcset: Option<&'a str>,
    /// Its displayed width and height in pixels, for the `<img>`'s `width`/`height` (so the
    /// page doesn't shift as it loads), if on record.
    pub(super) featured_image_width: Option<u32>,
    pub(super) featured_image_height: Option<u32>,
    /// This entry's term chips, resolved live (see [`resolve_chips`]) — direct assignments
    /// only, name-sorted for a deterministic display order.
    pub(super) terms: Vec<TermChipCtx>,
    pub(super) body: &'a str,
    /// Whether the entry takes new comments: its own setting and the site's both open
    /// ([`ferropress_core::comments_open::takes_comments`]). A theme may say so near the
    /// comments island, which itself shows "Comments are closed" instead of its form.
    pub(super) comments_open: bool,
    /// How many approved comments the entry has, replies included; composed live from
    /// [`crate::comment_counts`], so it never needs the page rebuilt.
    pub(super) comment_count: u32,
    /// The entry's own comments feed (`<permalink>/feed`, `…/feed/atom`), to advertise in
    /// `<head>`: set, as WordPress does, when the entry takes comments or has any; `None`
    /// otherwise and on the draft preview.
    pub(super) comments_feed: Option<FeedLinksCtx>,
    /// The post listed after this one (published earlier), composed live from the content
    /// index; `None` on a page, and on the oldest post.
    pub(super) older: Option<NeighbourCtx>,
    /// The post listed before this one (published later); `None` on a page, and on the
    /// newest post.
    pub(super) newer: Option<NeighbourCtx>,
    /// The site's newest published posts, shaped like a listing's `posts`, when the template
    /// rendering this page opts in (`recent_posts = n` in its `[page_templates]` entry);
    /// absent from every other template's context, which pays nothing for it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) recent_posts: Option<Vec<PostSummary>>,
}

/// A neighbouring post a single post's page links to (`older` / `newer`).
#[derive(Serialize)]
pub(super) struct NeighbourCtx {
    /// Its title, as the page shows titles; empty when the post is untitled.
    pub(super) title: String,
    /// Its permalink, percent-encoded for sending.
    pub(super) url: String,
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
    /// This page's own self-URL ("Site address" + its own href; root-relative when that is
    /// unset). Never points at a DIFFERENT page — a paginated page is canonical
    /// to itself, not to page 1. (An archive whose term id the live `TaxonomySet` can no
    /// longer resolve — the narrow `compose_archive` degrade window — also gets `None` here;
    /// see its doc comment.) Built the same way [`SingleCtx::canonical`] is — a
    /// `<link rel="canonical">` the base chrome emits when set.
    pub(super) canonical: Option<String>,
    /// The share-card (Open Graph / Twitter) fields — see [`MetaCtx`].
    pub(super) meta: MetaCtx,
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
    /// What the server can offer beyond static pages (`features.search`), see [`Features`].
    pub(super) features: Features,
    /// The rendered widget areas, keyed by area (`"sidebar"`, `"footer"`, …). The theme
    /// loops the areas it declares; an area with nothing to show is absent. See
    /// [`crate::WidgetBoard`].
    pub(super) widgets: &'a BTreeMap<String, Vec<crate::widgets::WidgetCtx>>,
    /// `Some` only when this is a term-archive listing — the theme conditionalizes its eyebrow
    /// on this field (`{% if archive %}` the heading, `{% else %}` the site-wide "Latest …").
    pub(super) archive: Option<ArchiveCtx>,
    /// `Some` on the post listing while the site has a live posts page
    /// (`reading.page_for_posts`): that page's title and URL, the listing's own address.
    /// `None` on an archive, and on a site whose listing is the front page.
    pub(super) posts_page: Option<PostsPageCtx>,
    /// The pagination control, `None` when the whole listing fits on one page — the theme
    /// conditionalizes its `<nav>` pager on this field.
    pub(super) pager: Option<PagerCtx>,
    pub(super) posts: Vec<PostSummary>,
    /// How many posts this listing holds across all its pages: every published post on the
    /// front page, the term's rolled-up posts on an archive (the same as `archive.total`).
    pub(super) total: usize,
}

/// The share-card fields every page exposes to its theme as `meta.*` — what the built-in theme
/// emits as Open Graph (`og:*`) and Twitter card (`twitter:*`) tags. Composed live from the
/// envelope + current settings. The two URL fields are ABSOLUTE or absent: the Open Graph
/// protocol has no relative URLs, so with "Site address" unset they are `None` (see
/// [`crate::site_url`]).
#[derive(Serialize)]
pub(super) struct MetaCtx {
    /// The entry's own title (no site-name suffix); the site title on the home galley.
    pub(super) title: String,
    /// Same text as the `<meta name="description">` (`page_description`).
    pub(super) description: Option<String>,
    /// `og:type`: `"article"` for a post, `"website"` for everything else.
    #[serde(rename = "type")]
    pub(super) kind: &'static str,
    /// `og:site_name`: the site title.
    pub(super) site_name: String,
    /// `og:url`: the canonical URL when it is absolute.
    pub(super) url: Option<String>,
    /// `og:image`: the featured image as an absolute URL.
    pub(super) image: Option<String>,
    /// `twitter:card`: `"summary_large_image"` with an image, else `"summary"`.
    pub(super) twitter_card: &'static str,
}

impl MetaCtx {
    /// Build the card fields. `canonical` is the page's canonical URL (absolute or not);
    /// `image_path` its featured image's site-relative `/media/{uuid}` URL.
    pub(super) fn new(
        settings: &SiteSettings,
        title: &str,
        description: Option<&str>,
        is_article: bool,
        canonical: Option<&str>,
        image_path: Option<&str>,
    ) -> Self {
        let base = crate::site_url::site_base(settings);
        let image = image_path.and_then(|p| crate::site_url::abs_url_strict(base, p));
        let site_name = settings.title_or_default().to_owned();
        MetaCtx {
            title: if title.trim().is_empty() {
                site_name.clone()
            } else {
                title.to_owned()
            },
            description: description.map(str::to_owned),
            kind: if is_article { "article" } else { "website" },
            site_name,
            url: canonical
                .filter(|c| c.starts_with("https://") || c.starts_with("http://"))
                .map(str::to_owned),
            twitter_card: if image.is_some() {
                "summary_large_image"
            } else {
                "summary"
            },
            image,
        }
    }
}

/// A listing archive's heading (`archive` in the home template): a term archive's or a date
/// archive's. Resolved LIVE at compose time — a term archive's envelope bakes only `term_id`
/// (see [`CachedTermArchive`]) and a date archive's only its period, so a term rename or a
/// date-format change needs no regeneration.
#[derive(Serialize)]
pub(crate) struct ArchiveCtx {
    /// Which kind of archive this is: `"term"`, `"date"` or `"author"`.
    pub(crate) kind: ArchiveKind,
    /// The heading: the term's name, the period's display name ("2024", "March 2024", or
    /// the day in the site's date format), or the author's display name.
    pub(crate) name: String,
    /// The term's description, if it has one (always `None` on a date or author archive).
    pub(crate) description: Option<String>,
    /// Every post the archive lists, across all its pages.
    pub(crate) total: usize,
    /// A term archive's taxonomy key (`"category"`, `"tag"`, …); `None` on the others.
    pub(crate) taxonomy: Option<String>,
    /// Whether a term archive's taxonomy is hierarchical (false on the others).
    pub(crate) hierarchical: bool,
    /// A date archive's period; `None` on the others.
    pub(crate) period: Option<PeriodCtx>,
    /// The archive's own feeds (a term or author archive's); `None` when it has none.
    pub(crate) feed: Option<FeedLinksCtx>,
}

/// [`ArchiveCtx::kind`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum ArchiveKind {
    Term,
    Date,
    Author,
}

/// A date archive's period: `month` and `day` are set as deep as the archive goes.
#[derive(Serialize)]
pub(crate) struct PeriodCtx {
    pub(crate) year: i32,
    pub(crate) month: Option<u8>,
    pub(crate) day: Option<u8>,
}

/// The root-relative hrefs of a page's own feeds (an archive's, or a post's or page's comments
/// feed), percent-encoded for sending.
#[derive(Serialize)]
pub(crate) struct FeedLinksCtx {
    pub(crate) rss: String,
    pub(crate) atom: String,
}

impl FeedLinksCtx {
    /// The feeds of the archive or entry at `base_href` (decoded, as
    /// [`TaxonomySet::archive_href`] and the content index build it): `{base}/feed` (RSS) and `{base}/feed/atom`, each percent-encoded once
    /// ([`ferropress_core::encode_path`]).
    pub(crate) fn under(base_href: &str) -> Self {
        let base = base_href.trim_end_matches('/');
        FeedLinksCtx {
            rss: encode_path(&format!("{base}/feed")),
            atom: encode_path(&format!("{base}/feed/atom")),
        }
    }
}

/// A term archive's heading in the exact shape `compose_archive` gives themes — for the theme
/// samples and the contract probes, so they can never drift from the real context.
pub(crate) fn sample_term_archive(
    name: &str,
    description: Option<&str>,
    total: usize,
    taxonomy: &str,
    hierarchical: bool,
    href: &str,
) -> serde_json::Value {
    serde_json::to_value(ArchiveCtx {
        kind: ArchiveKind::Term,
        name: name.to_owned(),
        description: description.map(str::to_owned),
        total,
        taxonomy: Some(taxonomy.to_owned()),
        hierarchical,
        period: None,
        feed: Some(FeedLinksCtx::under(href)),
    })
    .expect("an archive heading serializes")
}

/// A date archive's heading in the exact shape the date archive gives themes (see
/// [`sample_term_archive`]).
pub(crate) fn sample_date_archive(
    name: &str,
    total: usize,
    year: i32,
    month: Option<u8>,
    day: Option<u8>,
) -> serde_json::Value {
    serde_json::to_value(ArchiveCtx {
        kind: ArchiveKind::Date,
        name: name.to_owned(),
        description: None,
        total,
        taxonomy: None,
        hierarchical: false,
        period: Some(PeriodCtx { year, month, day }),
        feed: None,
    })
    .expect("an archive heading serializes")
}

/// An author archive's heading in the exact shape the author archive gives themes (see
/// [`sample_term_archive`]).
pub(crate) fn sample_author_archive(name: &str, total: usize, href: &str) -> serde_json::Value {
    serde_json::to_value(ArchiveCtx {
        kind: ArchiveKind::Author,
        name: name.to_owned(),
        description: None,
        total,
        taxonomy: None,
        hierarchical: false,
        period: None,
        feed: Some(FeedLinksCtx::under(href)),
    })
    .expect("an archive heading serializes")
}

/// One row in the front-page galley OR a term-archive listing (`compose_front` / `compose_archive`).
#[derive(Serialize)]
pub(super) struct PostSummary {
    pub(super) title: String,
    pub(super) url: String,
    pub(super) excerpt: String,
    /// The post's full rendered body, sanitized like [`SingleCtx::body`] (a theme emits it
    /// with `| safe`), for a theme that expands some rows in full.
    pub(super) body: String,
    /// The body before its read-more break, sanitized like `body`; empty without one.
    pub(super) lead: String,
    /// Whether the post has a read-more break.
    pub(super) has_more: bool,
    /// The break's own link text, when the author gave one.
    pub(super) more_text: Option<String>,
    pub(super) dateline: Option<String>,
    pub(super) author: Option<String>,
    /// The author's archive, the byline's link — the galley twin of [`SingleCtx::author_url`].
    pub(super) author_url: Option<String>,
    /// This row's term chips — the galley twin of [`SingleCtx::terms`].
    pub(super) terms: Vec<TermChipCtx>,
    /// The post's featured image (`/media/{uuid}`) — the listing thumbnail — if set.
    pub(super) featured_image: Option<String>,
    /// Its responsive `srcset`, if it has variants — the galley twin of
    /// [`SingleCtx::featured_image_srcset`].
    pub(super) featured_image_srcset: Option<String>,
    /// Its displayed width and height in pixels, if on record.
    pub(super) featured_image_width: Option<u32>,
    pub(super) featured_image_height: Option<u32>,
    /// Whether the post takes new comments — the galley twin of [`SingleCtx::comments_open`].
    pub(super) comments_open: bool,
    /// Its approved comments — the galley twin of [`SingleCtx::comment_count`].
    pub(super) comment_count: u32,
}

/// One resolved term chip: display name + canonical archive href (percent-encoded for
/// sending, [`ferropress_core::encode_path`]). Both fields are resolved
/// LIVE from the current [`TaxonomySet`] at compose time (see [`resolve_chips`]) — the
/// envelope bakes only the term *id*, so a term rename or re-parent is reflected on the next
/// request with no page regeneration, the same discipline as the byline name.
#[derive(Serialize)]
pub(super) struct TermChipCtx {
    pub(super) name: String,
    pub(super) href: String,
    /// The owning taxonomy's key (`"category"`, `"tag"`, …).
    pub(super) taxonomy: String,
    /// Whether the owning taxonomy is hierarchical (category-like) rather than flat
    /// (tag-like) — themes show the two kinds distinctly (the built-in theme files a post
    /// "under" its categories and lists its tags as chips).
    pub(super) hierarchical: bool,
}

/// A term chip as templates receive it, serialized from the real [`TermChipCtx`], for the
/// contexts a theme is checked with (the contract probes and the load-time smoke shapes). Built
/// from the struct rather than written out as JSON, so a probe chip always carries every field
/// a real one does: a theme that filters chips on a real field (`selectattr("hierarchical")`)
/// sees the same shape in a check as on a live page.
pub(crate) fn sample_chip(
    name: &str,
    href: &str,
    taxonomy: &str,
    hierarchical: bool,
) -> serde_json::Value {
    serde_json::to_value(TermChipCtx {
        name: name.to_owned(),
        href: href.to_owned(),
        taxonomy: taxonomy.to_owned(),
        hierarchical,
    })
    .expect("a term chip serializes")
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
            let entry = taxonomies.term(id)?;
            let href = encode_path(&taxonomies.archive_href(id)?);
            let hierarchical = taxonomies
                .taxonomy(&entry.taxonomy_key)
                .is_some_and(|t| t.hierarchical);
            Some((
                id,
                TermChipCtx {
                    name: entry.name.clone(),
                    href,
                    taxonomy: entry.taxonomy_key.clone(),
                    hierarchical,
                },
            ))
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
