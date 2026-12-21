//! The cached envelopes: the content-stable renders the prerender cache stores.

use super::*;

/// The format of the body markup baked into [`CachedPage::body`], [`CachedHomePost::body`]
/// and a feed item's `content`. Bump it whenever what the body bakes changes in a way a
/// cached page must not keep (an attribute the renderer or [`super::body`] writes, say):
/// an envelope carrying any other value, or none, fails to deserialize and is rebuilt on
/// first access, like any other shape drift (see [`CachedPage`]).
///
/// * 1 (0.11.1): image `sizes` no longer starts with `auto`. 0.11.0's bodies did, and
///   browsers laid those images out 150 px tall. Its envelopes have no `body_format`.
/// * 2 (0.12.0): a Kindle Instant Preview card's embed is its frame,
///   where it was a link to the card's URL.
/// * 3 (0.13.0): a body is baked with the site's typography setting (quotes and dashes
///   curled, or as typed), and a feed item records its body format too.
/// * 4 (0.14.0): an embedded form is its markup, where it was nothing.
/// * 5 (0.14.0): a YouTube video's embed is its player's frame, where it
///   was a link to the video; in a feed, every embed is its link (a Kindle card was its
///   frame there too).
/// * 6 (0.14.0): a read-more break is its anchor
///   (`<span id="more" class="fp-more">`), and a listing row bakes its lead.
/// * 7 (the release after 0.15.0): the body is unchanged, but the summary baked beside it
///   ([`CachedPage::summary`], [`CachedHomePost::summary_head`]) leaves out pictures' alt
///   texts and captions.
pub(crate) const BODY_FORMAT: u32 = 7;

/// Deserialize a `body_format`, refusing any value but [`BODY_FORMAT`].
pub(crate) fn current_body_format<'de, D: serde::Deserializer<'de>>(d: D) -> Result<u32, D::Error> {
    let found = u32::deserialize(d)?;
    if found == BODY_FORMAT {
        Ok(found)
    } else {
        Err(serde::de::Error::custom(format_args!(
            "body format {found}, expected {BODY_FORMAT}"
        )))
    }
}

/// The cached, per-object render of a page: the expensive block-tree -> HTML body
/// (with media `src`s already rewritten) plus the object's own metadata. This is
/// what the prerender cache stores (serialized as JSON). The chrome is NOT baked
/// in — it is composed live from the current [`SiteSettings`] on each request, so
/// the envelope only ever needs regenerating when the *content* changes.
///
/// `#[serde(deny_unknown_fields)]` makes the envelope **fail-closed on any shape
/// drift**: an envelope written by a different (older or newer) format — e.g. a
/// pre-`author_id` envelope that still carries the old resolved `author` name key —
/// fails to deserialize rather than deserializing to a lossy/wrong value. The read
/// path ([`serve_path`]) already treats a deserialize failure as a miss and
/// re-renders live, so a format change **self-heals on first access** instead of
/// silently serving a stale/blank page. (The persistent blob cache has no schema
/// version in its key and no prefix-delete, so this fail-closed-then-re-render is
/// how a cache migration happens.)
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CachedPage {
    /// The object's id, which places a post among its neighbours
    /// ([`ContentIndex::post_neighbours`](crate::content_index::ContentIndex::post_neighbours)).
    /// An envelope baked before this field existed fails to deserialize and is re-rendered on
    /// first access.
    pub id: u64,
    /// The entry's own title (the `<h1>` and part of the `<title>`).
    pub title: String,
    /// A short summary for the meta description / listing excerpt.
    pub excerpt: String,
    /// Publish instant (epoch millis, UTC) for the live-formatted dateline.
    pub published_at: Option<i64>,
    /// The author's `User` object id (posts only). The BYLINE NAME is **not** baked
    /// here — it is resolved LIVE from the [`AuthorDirectory`](crate::authors) at
    /// compose time, so an author rename is reflected on every one of their posts
    /// with no page regeneration (the cross-entity byline-staleness fix). The *id*
    /// itself is content-stable: it changes only when the post is re-linked to a
    /// different author, which is a Post edit and regenerates this envelope.
    ///
    /// A pre-existing envelope that stored the resolved `author` NAME (and no
    /// `author_id`) is a shape mismatch under `deny_unknown_fields`, so it fails to
    /// deserialize and is re-rendered live on first access — the byline self-heals
    /// rather than silently vanishing.
    pub author_id: Option<u64>,
    /// The featured image for the hero, if set.
    ///
    /// Named `featured`, where envelopes baked before responsive images had
    /// `featured_image` (a bare URL): every such envelope now fails to deserialize
    /// (`deny_unknown_fields`) and is re-rendered on first access, so its body gains the
    /// `srcset`s it was baked without too. Keep that in mind before renaming it back.
    pub featured: Option<FeaturedImage>,
    /// Whether this is a `Post` (shows a byline) vs a `Page` (does not).
    pub is_post: bool,
    /// The `Post.terms` M:N membership as BAKED ids only (posts only; a `Page` has no
    /// `terms` relation so this is always empty for one). The chip NAME + archive href are
    /// **not** baked here — they are resolved LIVE from the current
    /// [`TaxonomySet`](crate::taxonomies::TaxonomySet) at compose time (same discipline as
    /// [`author_id`](Self::author_id)'s byline name), so a term rename/re-parent is
    /// reflected on the next request with no page regeneration. Direct assignments only —
    /// never rolled up to ancestors. `#[serde(default)]` so a pre-taxonomy legacy envelope
    /// (missing this key entirely) deserializes to an empty chip list rather than failing
    /// (the `template` field's precedent).
    #[serde(default)]
    pub term_ids: Vec<u64>,
    /// The chosen theme template VALUE for a page (e.g. `"page-wide"`, `"page-chapter"`), or `None` for the
    /// default single template. Content-stable (a template edit is a Page save that
    /// regenerates this envelope), so it is cached rather than resolved live. Posts never set
    /// it. Composed at request time via
    /// [`template_name_for`](crate::page_templates::template_name_for), which falls back to the
    /// default on an absent value or one the rendering theme does not declare — so a legacy envelope with no `template` key
    /// deserializes to `None` (serde defaults a missing `Option`) and renders the default with
    /// NO re-render.
    #[serde(default)]
    pub template: Option<String>,
    /// Whether the entry's own setting takes new comments ([`ferropress_core::comments_open`]),
    /// for the theme's `comments_open`, which also needs the site's setting (read live, so
    /// closing the site rebuilds nothing). Closing or reopening the entry is a Post or Page
    /// save, which rebuilds this envelope. `#[serde(default)]` to open: an envelope baked
    /// before this field was baked when no entry could be closed, so it is served as is.
    #[serde(default = "comments_open_default")]
    pub comments_open: bool,
    /// The auto-summary of the body ([`tree_summary`]) — the meta/Open Graph description when
    /// neither the SEO description nor the excerpt is set. Baked with the body it is derived
    /// from, so the two always change together.
    pub summary: String,
    /// Stored SEO metadata (canonical/description), if present.
    pub seo: Option<Seo>,
    /// The rendered, media-rewritten block body (emitted `| safe`).
    pub body: String,
    /// [`BODY_FORMAT`] when [`Self::body`] was baked; any other value, or none, is a miss.
    #[serde(deserialize_with = "current_body_format")]
    pub body_format: u32,
}

/// The cached front page: either a configured static [`Page`](CachedFront::Static) or the
/// latest-posts [`galley`](CachedFront::Galley). Stored (serialized as JSON) at
/// [`cache_key`](crate::cache_key)`("/")`. Like [`CachedPage`], it holds only
/// **content-stable** data — the static case reuses the per-object envelope; the galley
/// stores raw `published_at` millis + author ids. The chrome, datelines, and byline names
/// are composed **live** in [`compose_front`], so a settings edit or an author rename is
/// reflected with no `/` regeneration.
///
/// The regen loop never *builds* this — it only **evicts** `/` (and, for the galley, every
/// paginated home page beyond it) when a change can reshape it (see
/// [`ServeEngine::apply_change`](crate::ServeEngine)); the read path ([`serve_front`]) is the
/// sole populator, rebuilding on the next request. An externally-tagged enum rejects an
/// unknown variant tag on deserialize, and the inner structs are `deny_unknown_fields`, so any
/// format drift fails to deserialize and self-heals on first access (the same discipline as
/// [`CachedPage`]). D2's `Galley` shape change (tuple → struct, to bake `total`/`page` — the
/// pager on a cache HIT must never touch the store) is one such drift: a pre-D2 `Galley([…])`
/// blob fails this shape and self-heals via the SAME re-render-on-first-access path, a one-time
/// cost.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) enum CachedFront {
    /// The configured static front page (a published `Page`): the SAME per-object envelope
    /// its own permalink caches, composed with `is_home = true`. Boxed so the (much larger)
    /// static variant does not bloat every galley envelope; the `Box` is transparent to serde
    /// (the on-disk JSON is identical to an unboxed `CachedPage`). Never paginates — D2's
    /// `/page/{n≥2}` on a static front is a 404 (nothing to paginate).
    Static(Box<CachedPage>),
    /// The latest-posts galley, one page's worth (newest first, capped at `posts_per_page`).
    Galley {
        rows: Vec<CachedHomePost>,
        /// The FULL published-post count (before slicing to one page) — the pager's
        /// `total_pages` arithmetic on a cache HIT must derive from this baked value, never a
        /// store re-scan (the store-free-hit invariant).
        total: usize,
        /// The 1-based page number this envelope holds.
        page: usize,
    },
}

/// One content-stable galley row. The dateline is formatted and the byline name is resolved
/// LIVE at compose time (from the settings + the author directory), so only the raw
/// `published_at` millis + the author id are cached — an author rename or a date-format
/// change needs no `/` regeneration.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CachedHomePost {
    /// The post's id, which its live `comment_count` is read by. Not `#[serde(default)]`: a
    /// listing envelope baked before this field fails to deserialize and is rebuilt on first
    /// access, rather than every row reading the count of post 0.
    pub id: u64,
    /// The post title (galley card headline + link text).
    pub title: String,
    /// The post permalink (`"/<slug>"`).
    pub url: String,
    /// The author's own excerpt, as written (may be empty). Shown whole when it has text
    /// ([`listing_excerpt`]).
    pub own_excerpt: String,
    /// The head of the body's plain text ([`summary_head`]), which the compose step cuts to
    /// the active theme's `[listing] excerpt_chars` when the author wrote no excerpt. Baked
    /// uncut because a listing envelope is theme-agnostic: a theme switch serves it as is.
    /// These two fields replaced a baked `excerpt` cut at a fixed length; an envelope from
    /// before them fails to deserialize and is rebuilt on first access.
    pub summary_head: String,
    /// The post's full rendered body, sanitized and media-rewritten exactly like its
    /// permalink's [`CachedPage::body`], so a theme can expand some rows in full (the newest
    /// few, say) and show the excerpt for the rest. Baked here, at build time, so a cache hit
    /// stays store-free. Every post edit evicts every listing (see `evict.rs`), and a
    /// plugin-config change evicts the listings when a published post bakes that plugin's
    /// block. Deliberately NOT `#[serde(default)]`: an envelope written before this field
    /// existed fails to deserialize and is rebuilt on first access, rather than serving rows
    /// with an empty body.
    pub body: String,
    /// The body before its read-more break ([`BlockTree::lead`]), baked like [`Self::body`]:
    /// what a theme shows of the post with a "Continue reading" link. Empty when the post
    /// has no break ([`Self::has_more`] false). Not `#[serde(default)]`, for the same reason
    /// as `body`; an envelope baked before it carries an older [`BODY_FORMAT`] anyway.
    pub lead: String,
    /// Whether the post has a read-more break.
    pub has_more: bool,
    /// The break's own link text (`<!--more Keep reading-->`), when it has one.
    pub more_text: Option<String>,
    /// [`BODY_FORMAT`] when [`Self::body`] was baked; any other value, or none, is a miss.
    #[serde(deserialize_with = "current_body_format")]
    pub body_format: u32,
    /// Publish instant (epoch millis, UTC) for the live-formatted dateline.
    pub published_at: Option<i64>,
    /// The author's `User` id; the byline NAME is resolved live from the author directory.
    pub author_id: Option<u64>,
    /// The post's `terms` M:N membership as baked ids only — same discipline as
    /// [`CachedPage::term_ids`], resolved to live chips at compose time. `#[serde(default)]`
    /// for legacy-envelope missing-key tolerance (the `Option` fields above predate this
    /// field and are NOT independently default-tolerant; only newly-added fields need it).
    #[serde(default)]
    pub term_ids: Vec<u64>,
    /// The post's featured image — the listing thumbnail. Baked like
    /// [`CachedPage::featured`] (and renamed from `featured_image` with it, for the same
    /// re-render): choosing an image is a Post save whose settling update evicts every
    /// listing that shows this row.
    pub featured: Option<FeaturedImage>,
    /// Whether the post's own setting takes new comments, for the theme's
    /// `posts[].comments_open` (with the site's, read live, as on the page). Closing
    /// or reopening is a Post save, which evicts every listing that shows the row. Defaults to
    /// open for an envelope baked before the field, as [`CachedPage::comments_open`] does.
    #[serde(default = "comments_open_default")]
    pub comments_open: bool,
}

/// What an envelope baked before `comments_open` existed holds: open, as every entry was then.
fn comments_open_default() -> bool {
    true
}

/// A featured image as the envelopes bake it: its URL, size and responsive `srcset`, all
/// read from its `Media` row when the envelope is built. A media item's original and size
/// never change after it is uploaded, so neither does any of this.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct FeaturedImage {
    /// The original's site-relative URL (`/media/{uuid}`), the `src`.
    pub url: String,
    /// The original's displayed width in pixels; `None` when not on record.
    pub width: Option<u32>,
    /// The original's displayed height in pixels; `None` when not on record.
    pub height: Option<u32>,
    /// Its variants and original as a `srcset` ([`ferropress_core::media_srcset`]); `None`
    /// when it has no variants.
    pub srcset: Option<String>,
}

impl FeaturedImage {
    /// The featured image a `Media` row describes, or `None` if its uuid is not a media
    /// token (a row no URL can name).
    pub(crate) fn of_media(media: &Object) -> Option<Self> {
        let token = match media.get("uuid") {
            Some(Value::String(uuid)) if is_media_token(uuid) => uuid.as_str(),
            _ => return None,
        };
        let dim = |field: &str| match media.get(field) {
            Some(Value::U32(n)) if *n > 0 => Some(*n),
            _ => None,
        };
        Some(Self {
            url: media_url(token),
            width: dim("width"),
            height: dim("height"),
            srcset: variant_source(media).and_then(|source| media_srcset(token, &source)),
        })
    }
}

/// The cached, content-stable render of a term archive listing (`/{taxonomy_key}/{chain}`):
/// the rolled-up post rows (own term + every descendant, deduped, newest first) for ONE page.
/// Like [`CachedFront::Galley`], the heading — the term's NAME and description — is NOT baked
/// here: it is resolved LIVE from the current [`TaxonomySet`] at compose time, so a term rename
/// needs no archive regeneration (a rename doesn't even reach here — the taxonomy slice's
/// pinned strategy blunt-EVICTS every archive on any `Taxonomy`/`Term` change instead of
/// precisely invalidating, so this envelope's `rows` are always rebuilt fresh on the next
/// request after one anyway; the live-heading discipline is what keeps a *hit* correct too, in
/// the window before that evict lands).
///
/// `page` exists from D1 on (always `1` here) so D2's `/page/{n}` pagination adds no new
/// envelope shape — no blob migration when it lands, just a wider range of valid `page` values
/// and `total`-derived page count. `deny_unknown_fields` for the same fail-closed-then-re-render
/// self-heal every other envelope uses.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CachedTermArchive {
    /// The term this archive lists (its own posts ∪ every descendant's, deduped). Resolved
    /// live at compose time for the heading name/description/href — never baked, so a rename
    /// or re-parent needs no regeneration (though the blunt evict above rebuilds it anyway).
    pub term_id: u64,
    /// This page's rows, reusing [`CachedHomePost`] so a row's dateline/byline/chips resolve
    /// identically to the front-page galley.
    pub rows: Vec<CachedHomePost>,
    /// The FULL deduped, published-only post count across the whole rollup (before slicing to
    /// one page) — the archive heading's count and D2's page-count arithmetic.
    pub total: usize,
    /// The 1-based page number this envelope holds. Always `1` in D1.
    pub page: usize,
}

/// The cached, content-stable render of ONE page of a date archive (`/{yyyy}`, `/{yyyy}/{mm}`,
/// `/{yyyy}/{mm}/{dd}`): the published posts whose publish instant falls in that period, in the
/// site's timezone, newest first. The heading (the period's display name) is composed live from
/// the period and the current settings; the rows bake exactly what a term archive's rows do.
///
/// The period is baked so a hit can be checked against the path that read it, like
/// [`CachedTermArchive::term_id`]. `deny_unknown_fields` for the shared fail-closed self-heal.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CachedDateArchive {
    /// The period this archive lists.
    pub period: DatePeriod,
    /// This page's rows (the same row shape as the galley and term archives).
    pub rows: Vec<CachedHomePost>,
    /// Every published post in the period (before slicing to one page): the heading's count and
    /// the pager's arithmetic. Never 0 — an empty period is a 404, not an empty archive.
    pub total: usize,
    /// The 1-based page number this envelope holds.
    pub page: usize,
}

/// The cached, content-stable render of ONE page of an author archive (`/author/{slug}`): the
/// author's published posts, newest first. The heading (the author's display name) is composed
/// live from the author directory; the rows bake exactly what a term archive's rows do.
///
/// The author's user id is baked so a hit can be checked against the user the path resolves
/// to now, like [`CachedTermArchive::term_id`]: a slug that passed to another account (one was
/// deleted, another given its slug) never serves the first one's posts. `deny_unknown_fields`
/// for the shared fail-closed self-heal.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CachedAuthorArchive {
    /// The `User` whose posts this archive lists.
    pub user_id: u64,
    /// This page's rows (the same row shape as the galley and term archives).
    pub rows: Vec<CachedHomePost>,
    /// Every published post of the author (before slicing to one page): the heading's count
    /// and the pager's arithmetic. Never 0 — an author with none is a 404.
    pub total: usize,
    /// The 1-based page number this envelope holds.
    pub page: usize,
}
