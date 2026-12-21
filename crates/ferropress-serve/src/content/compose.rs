//! Live composition: frame a cached envelope in chrome from the current settings.

use super::*;

use crate::comment_target::with_comments_page;

/// Render a specific (possibly **unpublished**) object through the real public theme,
/// **uncached**, for the authenticated new-tab draft preview.
///
/// This is the WordPress-style "preview draft in the real theme" path. It deliberately
/// reuses the exact serve pipeline — [`cached_page_from_object`] (the one shared block
/// renderer + media rewrite + metadata) framed by [`compose_single`] against the live
/// [`SiteSettings`] — so a preview is byte-for-byte what publishing would produce,
/// EXCEPT for the chrome preview banner and a forced `noindex`. It differs from
/// [`serve_path`]/[`resolve_path`] in two ways only:
///   * **No publish gate.** The caller (the admin preview route) has already loaded
///     and authorized the object, so a draft/pending/scheduled entity renders instead
///     of 404ing. The permalink read paths must never do this — only this authed path.
///   * **No cache.** Nothing is read from or written to the prerender [`BlobStore`](ferropress_core::ports::BlobStore)
///     cache, so previewing a draft can never populate the public cache with
///     unpublished content, and a preview always reflects the object as it is *now*.
///
/// `mode` is [`RenderMode::Preview`]; `type_name` is the object's store type
/// ([`POST_TYPE`]/[`PAGE_TYPE`]). The banner carries the object's status label.
#[allow(clippy::too_many_arguments)]
pub async fn render_preview(
    store: &Arc<dyn RhypeStore>,
    theme: &ThemeEngine,
    custom: &dyn CustomBlockRenderer,
    chrome: &Chrome<'_>,
    type_name: &'static str,
    obj: &Object,
) -> Resolved {
    let label = status_label(obj);
    // A draft has no public URL, so its forms post no `fp_from`.
    match cached_page_from_object(
        store,
        custom,
        RenderMode::Preview,
        Bake::of(chrome.settings),
        type_name,
        obj,
        None,
    )
    .await
    {
        // A preview shows the real theme's nav (composed from the live menus + index), but no
        // item is ever "current": a draft has no public URL, so `current_path` is `None`. (The
        // posts page's item is still a post's `current_parent`, as it will be once published.)
        Ok(page) => match compose_single(
            theme,
            chrome,
            &page,
            false,
            Some(&label),
            None,
            RecentPostsSource::uncached(store, custom),
        )
        .await
        {
            Ok(html) => Resolved::Found(html),
            Err(e) => Resolved::Error(e),
        },
        Err(e) => Resolved::Error(e.into()),
    }
}

/// A human-friendly banner label for a preview from the object's raw `status`
/// (`"draft"` → `"Draft"`). Empty/absent status falls back to `"Draft"` (a post always
/// carries one; this is belt-and-suspenders).
pub(super) fn status_label(obj: &Object) -> String {
    let raw = str_field(obj, "status");
    let mut chars = raw.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => "Draft".to_owned(),
    }
}

/// Compose the final single-page HTML: frame the cached envelope in chrome, with
/// the dateline formatted live per `settings.date_format` + `settings.timezone`.
///
/// `is_home` is `true` only when this page is standing in as the static front page
/// (the masthead marks the Front-page nav link current); an ordinary permalink or
/// preview passes `false`.
///
/// `preview_status` distinguishes the two callers: `None` is the ordinary public
/// render; `Some(label)` is the authenticated draft preview, which surfaces the
/// preview banner (the template reads `preview_status`) and forces `noindex`
/// regardless of the site's search-engine-visibility setting — a private,
/// unpublished view must never be indexable.
///
/// When the template the page renders with lists recent posts (its `[page_templates]` entry's
/// `recent_posts`), their rows come from `recent` (see [`RecentPostsSource`]); any other
/// template never reads it.
#[allow(clippy::too_many_arguments)]
pub(super) async fn compose_single(
    theme: &ThemeEngine,
    chrome: &Chrome<'_>,
    page: &CachedPage,
    is_home: bool,
    preview_status: Option<&str>,
    current_path: Option<&str>,
    recent: RecentPostsSource<'_>,
) -> Result<String, ResolveError> {
    // Pick the page's chosen template (default single for a post, an unset page, or a value
    // this theme does not declare — `template_name_for` resolves against this very engine).
    let template = template_name_for(page.template.as_deref(), |name| theme.has_template(name));
    let recent_posts = match theme.recent_posts_for(&template) {
        Some(count) => {
            let rows = recent
                .rows(chrome.settings, count)
                .await
                .map_err(ResolveError::Content)?;
            Some(post_summaries(theme, chrome, &rows))
        }
        None => None,
    };

    let dateline = page.published_at.map(|ms| {
        datefmt::format_datetime(ms, &chrome.settings.date_format, &chrome.settings.timezone)
    });

    // Resolve the byline name LIVE from the author directory (posts only): the
    // envelope carries only the author id, so a `User` rename shows here on the next
    // request with no page regeneration. An unknown id (e.g. a legacy envelope with
    // no id, or an author since deleted) simply renders as no byline.
    let author = if page.is_post {
        page.author_id.and_then(|id| chrome.authors.name(id))
    } else {
        None
    };
    // The byline's link, live too: the author's archive, when it has one to show.
    let author_url = if page.is_post {
        page.author_id.and_then(|id| chrome.author_url(id))
    } else {
        None
    };

    let mut site = chrome.site();
    if preview_status.is_some() {
        // A preview is an authenticated view of unpublished (or not-yet-live) content:
        // keep it out of every index no matter what the site setting says.
        site.noindex = true;
    }

    let description = meta_description(page);
    let canonical_path = current_path.map(|path| canonical_path(chrome, path, is_home));
    let canonical = page
        .seo
        .as_ref()
        .and_then(|s| s.canonical_url.as_deref())
        .filter(|c| !c.trim().is_empty())
        .map(str::to_owned)
        .or_else(|| {
            canonical_path.as_deref().map(|path| {
                let base = crate::site_url::site_base(chrome.settings);
                crate::site_url::abs_url(base, &encode_path(path))
            })
        });
    let meta = MetaCtx::new(
        chrome.settings,
        &page.title,
        description,
        page.is_post,
        canonical.as_deref(),
        page.featured.as_ref().map(|f| f.url.as_str()),
    );

    // The title as the page shows it (its heading and the document `<title>`); the meta tags
    // keep it as typed, as attribute values do everywhere.
    let typography = typography(chrome.settings);
    let shown_title = typography.text(&page.title);
    let neighbours = if page.is_post {
        chrome.index.post_neighbours(page.id, page.published_at)
    } else {
        PostNeighbours::default()
    };
    let neighbour = |entry: Option<&ContentEntry>| {
        entry.map(|entry| NeighbourCtx {
            title: typography.text(&entry.title),
            url: encode_path(&entry.href),
        })
    };
    // Read live: a moderation decision changes it with no page rebuilt.
    let comment_count = chrome.comment_counts.of(page.is_post, page.id);
    let comments_open = chrome.settings.comments_open && page.comments_open;
    // Advertised where WordPress advertises it: an entry taking comments or showing some.
    let comments_feed = (preview_status.is_none() && (comments_open || comment_count > 0))
        .then(|| {
            let entry_type = if page.is_post { POST_TYPE } else { PAGE_TYPE };
            chrome.index.href_of(entry_type, page.id)
        })
        .flatten()
        .map(|href| FeedLinksCtx::under(&href));
    let body = match chrome.front_links() {
        Some(links) => links.rewrite(&page.body),
        None => Cow::Borrowed(page.body.as_str()),
    };
    let ctx = SingleCtx {
        page_title: page_title(&shown_title, chrome.settings),
        page_description: description,
        canonical,
        meta,
        site,
        is_home,
        preview_status,
        nav: if page.is_post {
            chrome.posts_nav(canonical_path.as_deref())
        } else {
            chrome.nav(canonical_path.as_deref())
        },
        features: chrome.features,
        widgets: chrome.widget_areas(),
        title: &shown_title,
        dateline,
        kicker: None,
        author,
        author_url,
        author_initials: author.map(initials).unwrap_or_default(),
        featured_image: page.featured.as_ref().map(|f| f.url.as_str()),
        featured_image_srcset: page.featured.as_ref().and_then(|f| f.srcset.as_deref()),
        featured_image_width: page.featured.as_ref().and_then(|f| f.width),
        featured_image_height: page.featured.as_ref().and_then(|f| f.height),
        terms: resolve_chips(chrome.taxonomies, &page.term_ids),
        body: &body,
        // Closed site-wide closes every entry; open leaves the entry's own setting.
        comments_open,
        comment_count,
        comments_feed,
        older: neighbour(neighbours.older),
        newer: neighbour(neighbours.newer),
        recent_posts,
    };

    theme
        .render_async(&template, &ctx)
        .await
        // Kept whole: the HTTP layer logs it, the theme gate reports its template and line.
        .map_err(ResolveError::Theme)
}

/// The root-relative path a single page is canonical at: `/` for the front page — both when
/// served AT `/` (`is_home`) and when the configured static front page is rendered at its own
/// permalink (a visitor is redirected; a theme preview is not) — else the request path,
/// normalized the way the resolver keys it (one leading `/`, no trailing `/`).
pub(super) fn canonical_path(chrome: &Chrome<'_>, request_path: &str, is_home: bool) -> String {
    if is_home {
        return "/".to_owned();
    }
    let path = format!("/{}", slug_from_path(request_path));
    let front_href = chrome.index.front_page_href(chrome.settings.front_page_id);
    if front_href == Some(path.as_str()) {
        "/".to_owned()
    } else {
        path
    }
}

/// Shape cached listing rows into the theme's [`PostSummary`] rows: the dateline formatted and
/// the byline name + chips resolved LIVE (from the settings, the author directory and the
/// taxonomy set), and the excerpt cut to `theme`'s `[listing] excerpt_chars`
/// ([`listing_excerpt`]). Shared by the home galley and term archives so the two never drift.
pub(super) fn post_summaries(
    theme: &ThemeEngine,
    chrome: &Chrome<'_>,
    rows: &[CachedHomePost],
) -> Vec<PostSummary> {
    let excerpt_chars = excerpt_chars_of(theme);
    let typography = typography(chrome.settings);
    let front_links = chrome.front_links();
    let html = |html: &str| match &front_links {
        Some(links) => links.rewrite(html).into_owned(),
        None => html.to_owned(),
    };
    rows.iter()
        .map(|p| PostSummary {
            title: typography.text(&p.title),
            // Baked decoded (`/{slug}`), sent encoded.
            url: encode_path(&p.url),
            // Cut first, then curled, as WordPress trims an excerpt before it texturizes it.
            excerpt: typography.text(&listing_excerpt(
                &p.own_excerpt,
                &p.summary_head,
                excerpt_chars,
            )),
            body: html(&p.body),
            lead: html(&p.lead),
            has_more: p.has_more,
            // Shown as the author wrote it, curled like the title.
            more_text: p.more_text.as_deref().map(|t| typography.text(t)),
            dateline: p.published_at.map(|ms| {
                datefmt::format_datetime(
                    ms,
                    &chrome.settings.date_format,
                    &chrome.settings.timezone,
                )
            }),
            author: p
                .author_id
                .and_then(|id| chrome.authors.name(id))
                .map(str::to_owned),
            author_url: p.author_id.and_then(|id| chrome.author_url(id)),
            terms: resolve_chips(chrome.taxonomies, &p.term_ids),
            featured_image: p.featured.as_ref().map(|f| f.url.clone()),
            featured_image_srcset: p.featured.as_ref().and_then(|f| f.srcset.clone()),
            featured_image_width: p.featured.as_ref().and_then(|f| f.width),
            featured_image_height: p.featured.as_ref().and_then(|f| f.height),
            comments_open: chrome.settings.comments_open && p.comments_open,
            comment_count: chrome.comment_counts.post(p.id),
        })
        .collect()
}

/// Resolve listing page `page` served `at` the root or the posts page, **uncached** (the
/// SSR-on-demand form used by [`resolve_path`] + tests): build the envelope
/// ([`ListingAt::build`]), then [`compose_front`] it live. The cache-first hot path is
/// [`serve_front`]; both share the build and the compose, so the cached and uncached listing
/// pages are byte-for-byte identical. `Ok(None)` from the build (an out-of-range page, or
/// `page >= 2` on a static front) is [`Resolved::NotFound`].
#[allow(clippy::too_many_arguments)]
pub(super) async fn front_page(
    store: &Arc<dyn RhypeStore>,
    theme: &ThemeEngine,
    custom: &dyn CustomBlockRenderer,
    chrome: &Chrome<'_>,
    at: ListingAt,
    page: usize,
) -> Resolved {
    match at.build(store, custom, chrome.settings, page).await {
        Ok(Some(front)) => match compose_front(
            theme,
            chrome,
            &front,
            at,
            RecentPostsSource::uncached(store, custom),
        )
        .await
        {
            Ok(html) => Resolved::Found(html),
            Err(e) => Resolved::Error(e),
        },
        Ok(None) => Resolved::NotFound,
        Err(e) => Resolved::Error(e.into()),
    }
}

/// Compose the final HTML of a listing page from a cached [`CachedFront`], live, served `at`
/// the root or the posts page. The static case (only ever at the root) is framed exactly like
/// its own permalink (only the `is_home` nav flag differs); a galley page is
/// [`compose_galley`] — so a settings edit or an author rename is reflected with no
/// regeneration, exactly as on the single-page path. A static front's head also names the page
/// shown, for its comments ([`crate::comment_target`]).
pub(super) async fn compose_front(
    theme: &ThemeEngine,
    chrome: &Chrome<'_>,
    front: &CachedFront,
    at: ListingAt,
    recent: RecentPostsSource<'_>,
) -> Result<String, ResolveError> {
    match front {
        // A static front never paginates (page is always 1), so its own path (the site root)
        // is always current.
        CachedFront::Static(page) => {
            let html = compose_single(theme, chrome, page, true, None, Some("/"), recent).await?;
            Ok(with_comments_page(html, page.id))
        }
        CachedFront::Galley { rows, total, page } => {
            compose_galley(theme, chrome, rows, *total, *page, at).await
        }
    }
}

/// Compose a term archive's final HTML from its cached [`CachedTermArchive`] envelope, live —
/// REUSES [`HOME_TEMPLATE`] (same shape as the front-page galley: an eyebrow + an `<ol>` of
/// rows), with `archive: Some(ArchiveCtx { .. })` swapping the theme's eyebrow for the term's
/// own heading. The heading's name/description, the canonical href, and the nav's
/// `current_path` are ALL resolved live from `taxonomies` — the envelope bakes only `term_id`
/// (identity-independence: a rename/re-parent needs no regeneration).
///
/// A term id the current [`TaxonomySet`] can no longer resolve (only reachable in the narrow
/// window between a rename/delete and the taxonomy slice's blunt archive evict landing — see
/// [`ServeEngine::apply_change`](crate::ServeEngine)) degrades to an EMPTY heading rather than
/// erroring: the row list still renders, the page just self-heals fully once the evict catches
/// up on the very next request.
pub(super) async fn compose_archive(
    theme: &ThemeEngine,
    chrome: &Chrome<'_>,
    archive: &CachedTermArchive,
) -> Result<String, ResolveError> {
    let entry = chrome.taxonomies.term(archive.term_id);
    let name = entry.map(|e| e.name.clone()).unwrap_or_default();
    let description = entry.and_then(|e| {
        if e.description.trim().is_empty() {
            None
        } else {
            Some(e.description.clone())
        }
    });
    let taxonomy = entry.and_then(|e| chrome.taxonomies.taxonomy(&e.taxonomy_key));
    // The archive's own (page-1) href — the base every page's own path + the pager's hrefs
    // are built from. `None` only in the narrow degrade window (see the doc comment above);
    // every page then falls back to no current-path match and no canonical, still a safe
    // (if unideal) render rather than a panic or an error.
    let base_href = chrome.taxonomies.archive_href(archive.term_id);
    let heading = ArchiveCtx {
        kind: ArchiveKind::Term,
        name,
        description,
        total: archive.total,
        taxonomy: taxonomy.map(|t| t.key.clone()),
        hierarchical: taxonomy.is_some_and(|t| t.hierarchical),
        period: None,
        feed: base_href.as_deref().map(FeedLinksCtx::under),
    };
    compose_listing(
        theme,
        chrome,
        heading,
        base_href,
        archive.page,
        &archive.rows,
    )
    .await
}

/// Compose one page of a LISTING archive (a term or a date archive) around its live
/// `heading`: REUSES [`HOME_TEMPLATE`] (the galley's shape), with `archive: Some(heading)`
/// swapping the theme's eyebrow for the archive's own heading. `base_href` is the archive's
/// page-1 href (`None` only while a term archive's term is mid-rename); this page's own path,
/// the canonical URL, the pager and the nav's `current_path` are all built from it.
pub(super) async fn compose_listing(
    theme: &ThemeEngine,
    chrome: &Chrome<'_>,
    heading: ArchiveCtx,
    base_href: Option<String>,
    page: usize,
    rows: &[CachedHomePost],
) -> Result<String, ResolveError> {
    let total = heading.total;
    // This page's own path (EXACT-match aria_current: page 2+ is not current at the base href).
    let current_path = base_href.as_ref().map(|h| {
        if page > 1 {
            format!("{h}/page/{page}")
        } else {
            h.clone()
        }
    });
    let mut page_title = page_title(&heading.name, chrome.settings);
    if page > 1 {
        page_title = format!("{page_title} — Page {page}");
    }
    // Self-URL canonical (never point at page 1) once there IS a current path to point at.
    // `current_path` is decoded (it is also the nav's current-item key); the URL is encoded.
    let canonical = current_path.as_deref().map(|p| {
        crate::site_url::abs_url(crate::site_url::site_base(chrome.settings), &encode_path(p))
    });
    // An archive's description is its own (a term's); one without falls back to the site
    // tagline, so every listing still carries a description.
    let page_description = heading.description.clone().or_else(|| {
        (!chrome.settings.tagline.trim().is_empty()).then(|| chrome.settings.tagline.clone())
    });
    let meta = MetaCtx::new(
        chrome.settings,
        &heading.name,
        page_description.as_deref(),
        false,
        canonical.as_deref(),
        None,
    );
    let pager = base_href.as_deref().and_then(|base| {
        build_pager(page, total, chrome.settings.posts_per_page, base, |n| {
            format!("{base}/page/{n}")
        })
    });

    let posts = post_summaries(theme, chrome, rows);

    let ctx = HomeCtx {
        page_title,
        page_description,
        canonical,
        meta,
        site: chrome.site(),
        is_home: false,
        preview_status: None,
        nav: chrome.posts_nav(current_path.as_deref()),
        features: chrome.features,
        widgets: chrome.widget_areas(),
        archive: Some(heading),
        posts_page: None,
        pager,
        posts,
        total,
    };

    theme
        .render_async(HOME_TEMPLATE, &ctx)
        .await
        .map_err(ResolveError::Theme)
}

/// One resolved pagination control for a listing (home or archive): hrefs for the adjacent
/// pages + the current page / total pages, derived LIVE from a BAKED `total` + the LIVE
/// `posts_per_page` — pure arithmetic, no store touch, so a cache HIT renders the pager with
/// zero I/O. `None` when the whole listing fits on one page (no pager needed at all).
#[derive(Serialize)]
pub(super) struct PagerCtx {
    /// Href of the next-OLDER page (`page + 1`), or `None` on the last page. The D3
    /// endless-scroll loader's fetch target (`data-fp-next` in the theme markup).
    older: Option<String>,
    /// Href of the next-NEWER page (`page - 1`); page 2's "newer" is the bare base href
    /// (never a `/page/1` URL — page 1 has no suffix). `None` on page 1.
    newer: Option<String>,
    page: usize,
    total_pages: usize,
}

/// The page count a listing's baked `total` + the LIVE `posts_per_page` arithmetic yields —
/// shared by [`build_pager`] (the composed pager's `total_pages`) and the out-of-range CHEAP
/// GATE ([`home_range_gate`]/[`archive_range_gate`], F4) so the two can never independently
/// drift on what "in range" means. Always at least 1 (an empty listing is still a valid single
/// page, never zero pages).
pub(super) fn total_pages(total: usize, posts_per_page: u32) -> usize {
    let per_page = (posts_per_page as usize).max(1);
    total.div_ceil(per_page).max(1)
}

/// Build [`PagerCtx`] for one listing page. `base_href` is page 1's own href (`"/"` for home,
/// the archive's own [`TaxonomySet::archive_href`] for a term); `paged_href(n)` builds page
/// `n`'s href for `n >= 2`. Both are decoded; the pager's hrefs are them percent-encoded once
/// ([`ferropress_core::encode_path`]).
pub(super) fn build_pager(
    page: usize,
    total: usize,
    posts_per_page: u32,
    base_href: &str,
    paged_href: impl Fn(usize) -> String,
) -> Option<PagerCtx> {
    let total_pages = total_pages(total, posts_per_page);
    if total_pages <= 1 {
        return None;
    }
    let newer = (page > 1).then(|| {
        encode_path(&if page == 2 {
            base_href.to_owned()
        } else {
            paged_href(page - 1)
        })
    });
    let older = (page < total_pages).then(|| encode_path(&paged_href(page + 1)));
    Some(PagerCtx {
        older,
        newer,
        page,
        total_pages,
    })
}

/// The document `<title>`: `"Entry — Site"`, or just the site title when the entry
/// has none.
pub(super) fn page_title(title: &str, settings: &SiteSettings) -> String {
    let site = settings.title_or_default();
    if title.trim().is_empty() {
        site.to_owned()
    } else {
        format!("{title} — {site}")
    }
}

/// The `<meta name="description">`: the stored SEO description, else the excerpt, else the
/// body's auto-summary, else nothing (an empty body).
pub(super) fn meta_description(page: &CachedPage) -> Option<&str> {
    let non_empty = |s: &str| !s.trim().is_empty();
    page.seo
        .as_ref()
        .and_then(|s| s.meta_description.as_deref())
        .filter(|s| non_empty(s))
        .or_else(|| non_empty(&page.excerpt).then_some(page.excerpt.as_str()))
        .or_else(|| non_empty(&page.summary).then_some(page.summary.as_str()))
}

/// Up to two uppercased initials from a display name (the byline avatar).
pub(super) fn initials(name: &str) -> String {
    name.split_whitespace()
        .filter_map(|w| w.chars().next())
        .take(2)
        .collect::<String>()
        .to_uppercase()
}
