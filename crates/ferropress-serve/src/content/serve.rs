//! Cache-first resolution: the read path that serves envelopes from the prerender cache
//! and writes them through on a miss.

use super::*;

/// Cache-first resolution: the static-first hot path the HTTP fallback calls.
///
/// The site root is rendered live (the galley depends on the whole post set +
/// `posts_per_page`, so it is not blob-cached in v1). For a permalink:
///
/// 1. Try the prerender cache (`cache.get(cache_key(path))`). On a hit, deserialize
///    the [`CachedPage`] envelope and compose chrome around it with the current
///    settings — **no store lookup, no block re-render**. A corrupt/legacy entry
///    that fails to deserialize is treated as a miss.
/// 2. On a miss, build the envelope (block tree -> HTML + metadata), write it
///    *through* to the cache, and compose. `NotFound` / `Error` are never cached.
///
/// The cache is **best-effort**: a blob read or write failure never fails the
/// request — it degrades to render-on-demand, never a 500. The change-driven regen
/// loop ([`ServeEngine::regen_loop`](crate::ServeEngine::regen_loop)) keeps
/// populated envelopes fresh.
///
/// `cache` is this request's [`RenderTicket`], taken (with
/// [`PrerenderCache::begin_render`](crate::PrerenderCache::begin_render)) BEFORE the
/// caller read the live snapshots passed alongside it. Every write-through carries its
/// tag, so a render the regen loop (or a resync) overtook between the build and the
/// write never replaces the newer entry, the eviction, or the invalidation.
#[allow(clippy::too_many_arguments)]
pub async fn serve_path(
    store: &Arc<dyn RhypeStore>,
    cache: &RenderTicket,
    theme: &ThemeEngine,
    custom: &dyn CustomBlockRenderer,
    chrome: &Chrome<'_>,
    path: &str,
) -> Resolved {
    let term_path = slug_from_path(path);
    if term_path.is_empty() {
        // The front page is blob-cached too (a `CachedFront` envelope at `/`), composed
        // live from the current settings + author directory. `serve_front` is cache-first
        // (build + write-through on a miss); the change-driven regen loop EVICTS `/` when a
        // content/settings change can reshape it, and this read path is the sole populator.
        return serve_front(store, cache, theme, custom, chrome, ListingAt::Root, 1).await;
    }

    // A structural `/page/{n}` suffix, claim-only-on-resolve — mirrors `resolve_path`'s: only
    // consumed when the stripped base actually resolves (empty -> home, else an archive
    // chain), otherwise fall through with the FULL original path/term_path below (a real
    // nested Page whose own path happens to end `.../page/{n}` still resolves as itself).
    if let Some((base, page)) = strip_page_suffix(term_path) {
        if base.is_empty() {
            return serve_front(store, cache, theme, custom, chrome, ListingAt::Root, page).await;
        }
        if let Some(term_id) = chrome.taxonomies.resolve_archive_path(base) {
            return serve_archive(store, cache, theme, custom, chrome, term_id, base, page).await;
        }
        if chrome.posts_page_at(base).is_some() {
            let at = ListingAt::PostsPage;
            return serve_front(store, cache, theme, custom, chrome, at, page).await;
        }
    }

    // Claim-only-on-resolve: intercept BEFORE the permalink cache key/read below, so a live
    // term archive always wins at its own path. `resolve_archive_path` requires a FULL chain
    // under a live taxonomy key — a bare `/category` (the key alone) does not resolve, so it
    // falls through untouched to the ordinary permalink flow (and, from there, to the normal
    // 404 if nothing else claims it either). `None` here is never write-through-cached — there
    // is nothing to cache for a path nobody claims.
    if let Some(term_id) = chrome.taxonomies.resolve_archive_path(term_path) {
        return serve_archive(store, cache, theme, custom, chrome, term_id, term_path, 1).await;
    }

    // The posts page (`reading.page_for_posts`) is the post listing at its path, never the page
    // as a single: claimed before the permalink cache, so its own envelope (kept fresh by the
    // regen loop for when it stops being the posts page) is not served while it is one.
    if chrome.posts_page_at(term_path).is_some() {
        return serve_front(store, cache, theme, custom, chrome, ListingAt::PostsPage, 1).await;
    }

    let key = cache_key(path);

    // 1. Cache read. A hit -> compose chrome around the stored envelope. A
    //    `NotFound` is an ordinary miss; any other error (or a non-envelope entry)
    //    degrades to a fresh render.
    match cache.get(&key).await {
        Ok(bytes) => match serde_json::from_slice::<CachedPage>(&bytes) {
            Ok(page) => {
                return match compose_single(
                    theme,
                    chrome,
                    &page,
                    false,
                    None,
                    Some(path),
                    RecentPostsSource::cached(store, custom, cache),
                )
                .await
                {
                    Ok(html) => Resolved::Found(html),
                    Err(e) => Resolved::Error(e),
                };
            }
            Err(e) => {
                // The entry doesn't match the current `CachedPage` shape: either a
                // corrupt/non-envelope blob, or — after a format change — a legacy
                // envelope rejected by `deny_unknown_fields` (e.g. one that still
                // carries the old resolved `author` name). Either way, don't serve
                // garbage or a lossy render: fall through to re-render live and
                // write-through the current-format envelope (the cache self-heals on
                // first access). One log line per stale entry, once.
                tracing::warn!(%path, error = %e, "prerender cache entry not in the current envelope format; re-rendering");
            }
        },
        Err(CoreError::NotFound { .. }) => {
            // Ordinary cache miss — fall through to render-on-demand.
        }
        Err(e) => {
            tracing::warn!(%path, error = %e, "prerender cache read failed; falling back to render");
        }
    }

    // 2. Miss: build the envelope, populate the cache (write-through), compose.
    match build_page(store, custom, Bake::of(chrome.settings), path).await {
        Ok(Some(page)) => {
            match serde_json::to_vec(&page) {
                Ok(bytes) => {
                    if let Err(e) = cache.fill(&key, bytes).await {
                        // Populate-on-miss is best-effort: a write failure must not
                        // fail the request — log it and serve the render anyway.
                        tracing::warn!(%path, error = %e, "prerender cache write-through failed; serving uncached render");
                    }
                }
                Err(e) => {
                    tracing::warn!(%path, error = %e, "could not serialize page envelope for the cache; serving uncached render");
                }
            }
            match compose_single(
                theme,
                chrome,
                &page,
                false,
                None,
                Some(path),
                RecentPostsSource::cached(store, custom, cache),
            )
            .await
            {
                Ok(html) => Resolved::Found(html),
                Err(e) => Resolved::Error(e),
            }
        }
        // No post or page lives here: last, a date or author archive (content always wins
        // over one).
        Ok(None) => {
            if let Some((period, page)) =
                date_archive::date_archive_target(chrome.settings, term_path)
            {
                return date_archive::serve_date_archive(
                    store, cache, theme, custom, chrome, period, page,
                )
                .await;
            }
            match author_archive_target(chrome.settings, chrome.authors, term_path) {
                Some(target) => {
                    author_archive::serve_author_archive(
                        store, cache, theme, custom, chrome, &target,
                    )
                    .await
                }
                None => Resolved::NotFound,
            }
        }
        Err(e) => Resolved::Error(e.into()),
    }
}

/// Cache-first resolution of a page of the post listing `at` the site root (`/` and its
/// `/page/{n}`) or the posts page (its path and its `/page/{n}`), mirroring [`serve_path`] for
/// permalinks.
///
/// 1. Try the prerender cache ([`ListingAt::cache_key`]: the root's page 1 at
///    `cache_key("/")`, every other page in the home-pagination subtree). On a hit, deserialize the
///    [`CachedFront`] envelope and compose it live (chrome + datelines + bylines + the pager —
///    from the current settings + author directory + the envelope's baked `total`, **no store
///    scan, no block re-render**). A corrupt/legacy entry that fails to deserialize is treated
///    as a miss (self-heal).
/// 2. On a miss, build the envelope ([`ListingAt::build`]: a static Page or a galley page-slice
///    at the root, a galley page-slice at the posts page), write it
///    *through* to the cache, and compose. `Ok(None)` (an out-of-range page, or `page >= 2` on
///    a static front — it never paginates) is [`Resolved::NotFound`] with NO write-through:
///    there is nothing to cache for a page that does not exist.
///
/// The cache is **best-effort** (a blob fault degrades to a live render, never a 500). The
/// regen loop keeps `/` (and every paginated home page) fresh by **evicting** on a reshaping
/// change; this read path is the sole *populator*. A write-through that built from state S and
/// lands after an eviction for a later change is refused: it carries the `cache` ticket's tag,
/// which is older than the eviction (see [`PrerenderCache`](crate::PrerenderCache)).
#[allow(clippy::too_many_arguments)]
pub(super) async fn serve_front(
    store: &Arc<dyn RhypeStore>,
    cache: &RenderTicket,
    theme: &ThemeEngine,
    custom: &dyn CustomBlockRenderer,
    chrome: &Chrome<'_>,
    at: ListingAt,
    page: usize,
) -> Resolved {
    let key = at.cache_key(page);

    match cache.get(&key).await {
        Ok(bytes) => match serde_json::from_slice::<CachedFront>(&bytes) {
            Ok(front) => {
                return match compose_front(
                    theme,
                    chrome,
                    &front,
                    at,
                    RecentPostsSource::cached(store, custom, cache),
                )
                .await
                {
                    Ok(html) => Resolved::Found(html),
                    Err(e) => Resolved::Error(e),
                };
            }
            Err(e) => {
                // Not the current `CachedFront` shape (corrupt, or a legacy/format-drifted
                // entry rejected by the enum tag / `deny_unknown_fields`): re-render live and
                // write-through the current format — the cache self-heals on first access.
                tracing::warn!(page, error = %e, "home prerender cache entry not in the current format; re-rendering");
            }
        },
        Err(CoreError::NotFound { .. }) => {
            // Ordinary cache miss — fall through to render-on-demand.
        }
        Err(e) => {
            tracing::warn!(page, error = %e, "home prerender cache read failed; falling back to render");
        }
    }

    // Out-of-range CHEAP GATE (F4 / review finding C5): before paying for the FULL published-
    // post scan `build_front`/`build_galley` runs, check whether page 1's OWN cached envelope
    // already proves `page` is out of range — one blob read instead of a full store scan. Only
    // a real, currently-cached page 1 can arm this (see `home_range_gate`); when it can't
    // (never cached, or stale/corrupt), fall through and pay for the query exactly as before.
    if page > 1
        && let Some(pages) = home_range_gate(cache, chrome.settings, at).await
        && page > pages
    {
        return Resolved::NotFound;
    }

    match at.build(store, custom, chrome.settings, page).await {
        Ok(Some(front)) => {
            match serde_json::to_vec(&front) {
                Ok(bytes) => {
                    if let Err(e) = cache.fill(&key, bytes).await {
                        tracing::warn!(page, error = %e, "home prerender cache write-through failed; serving uncached render");
                    }
                }
                Err(e) => {
                    tracing::warn!(page, error = %e, "could not serialize the home envelope for the cache; serving uncached render");
                }
            }
            match compose_front(
                theme,
                chrome,
                &front,
                at,
                RecentPostsSource::cached(store, custom, cache),
            )
            .await
            {
                Ok(html) => Resolved::Found(html),
                Err(e) => Resolved::Error(e),
            }
        }
        // Out of range (or page >= 2 on a static front, which never paginates): a 404 that is
        // NEVER write-through-cached — there is nothing to cache for a page that doesn't exist
        // (`page`'s own key stays empty). But ARM the gate above for next time: build +
        // write-through page 1's OWN envelope at its OWN key (real content at its real key,
        // never an orphan) — the gate check above short-circuits the SAME (or any other
        // out-of-range) probe on every subsequent request, so repeat abuse costs one blob read,
        // not a repeated full scan. Best-effort: a failure here changes nothing about THIS
        // response.
        Ok(None) => {
            arm_home_range_gate(store, cache, custom, chrome.settings, at).await;
            Resolved::NotFound
        }
        Err(e) => Resolved::Error(e.into()),
    }
}

/// The out-of-range CHEAP GATE for [`serve_front`]'s paginated miss path (F4 / review finding
/// C5): read page 1's OWN cached envelope `at` this place (never the store) and, if present and current-shape,
/// return its total page count — `None` when page 1 has never been cached, or its entry is
/// stale/corrupt, in which case the caller falls through to the ordinary (expensive) query
/// exactly as before this gate existed. A [`CachedFront::Static`] front never paginates, so it
/// always reports exactly 1 page; a [`CachedFront::Galley`]'s count is derived from its baked
/// `total` + the LIVE `posts_per_page` (the same arithmetic [`build_pager`] uses, via
/// [`total_pages`], so the two can never disagree on what "in range" means).
pub(super) async fn home_range_gate(
    cache: &RenderTicket,
    settings: &SiteSettings,
    at: ListingAt,
) -> Option<usize> {
    let bytes = cache.get(&at.cache_key(1)).await.ok()?;
    let front: CachedFront = serde_json::from_slice(&bytes).ok()?;
    Some(match front {
        CachedFront::Static(_) => 1,
        CachedFront::Galley { total, .. } => total_pages(total, settings.posts_per_page),
    })
}

/// ARM [`home_range_gate`] after an out-of-range home-pagination miss (F4): build + write-
/// through page 1's OWN envelope at its OWN key, so a later request — abusive or legitimate —
/// hits the cheap gate instead of repeating the full scan. Best-effort, exactly like every
/// other write-through in this module: any failure here is logged and swallowed, never
/// surfaced to the caller (it only means the gate stays unarmed).
pub(super) async fn arm_home_range_gate(
    store: &Arc<dyn RhypeStore>,
    cache: &RenderTicket,
    custom: &dyn CustomBlockRenderer,
    settings: &SiteSettings,
    at: ListingAt,
) {
    match at.build(store, custom, settings, 1).await {
        Ok(Some(front)) => match serde_json::to_vec(&front) {
            Ok(bytes) => {
                if let Err(e) = cache.fill(&at.cache_key(1), bytes).await {
                    tracing::warn!(error = %e, "arming the home out-of-range gate: write-through failed");
                }
            }
            Err(e) => {
                tracing::warn!(error = %e, "arming the home out-of-range gate: could not serialize page 1");
            }
        },
        // Page 1 itself came back out of range — cannot happen in practice (page 1 always
        // builds; see `build_front`'s own doc), but if it ever did there is nothing to arm.
        Ok(None) => {}
        Err(e) => {
            tracing::warn!(error = %e, "arming the home out-of-range gate: page 1 build failed");
        }
    }
}

/// Cache-first resolution of one PAGE of a term archive (`/{taxonomy_key}/{chain}` or
/// `/{taxonomy_key}/{chain}/page/{n}`), mirroring [`serve_front`] for the site root: try the
/// archive-namespaced cache ([`archive_cache_key`]) and compose live (pager included, from the
/// baked `total`) on a hit; on a miss, [`build_archive`] (the rollup), write-through, and
/// compose. `term_path` is the ALREADY-RESOLVED, trimmed chain (the caller's
/// `taxonomies.resolve_archive_path` succeeded on it) — the exact string both the cache key
/// and the archive's own canonical href are built from, so they can never drift.
///
/// An archive whose rollup is empty is a VALID page 1 (the empty-galley shape), never a 404;
/// `page >= 2` past the last real page IS a 404, with NO write-through (nothing to cache for a
/// page that doesn't exist). Only a path nobody's `resolve_archive_path` claims 404s outside
/// this function entirely (the caller's job). The cache is best-effort, exactly like
/// [`serve_front`].
#[allow(clippy::too_many_arguments)]
pub(super) async fn serve_archive(
    store: &Arc<dyn RhypeStore>,
    cache: &RenderTicket,
    theme: &ThemeEngine,
    custom: &dyn CustomBlockRenderer,
    chrome: &Chrome<'_>,
    term_id: u64,
    term_path: &str,
    page: usize,
) -> Resolved {
    let key = archive_cache_key(term_path, page);

    match cache.get(&key).await {
        Ok(bytes) => match serde_json::from_slice::<CachedTermArchive>(&bytes) {
            // The blob's KEY is path-derived but its IDENTITY is baked (`term_id`) — nothing
            // ties them together except the blunt subtree evict, which is best-effort and
            // racy against an in-flight write-through (F5 / review finding C6: a rename+evict
            // can land WHILE an old request is still building, so its stale envelope re-lands
            // under the NEW owner's path after the evict already ran). Verify they still agree
            // before trusting the hit; a mismatch is treated as a MISS below, which rebuilds +
            // overwrites the blob with the path's actual current owner — self-healing exactly
            // like a format-drifted entry does.
            Ok(archive) if archive.term_id == term_id => {
                return match compose_archive(theme, chrome, &archive).await {
                    Ok(html) => Resolved::Found(html),
                    Err(e) => Resolved::Error(e),
                };
            }
            Ok(archive) => {
                tracing::warn!(
                    %term_path, page, cached_term_id = archive.term_id, resolved_term_id = term_id,
                    "term-archive cache entry's baked term_id disagrees with this path's current owner; rebuilding"
                );
            }
            Err(e) => {
                // Not the current `CachedTermArchive` shape: re-render live and write-through
                // the current format — the cache self-heals on first access, same discipline
                // as every other envelope here.
                tracing::warn!(%term_path, page, error = %e, "term-archive prerender cache entry not in the current format; re-rendering");
            }
        },
        Err(CoreError::NotFound { .. }) => {
            // Ordinary cache miss — fall through to render-on-demand.
        }
        Err(e) => {
            tracing::warn!(%term_path, page, error = %e, "term-archive prerender cache read failed; falling back to render");
        }
    }

    // Out-of-range CHEAP GATE (F4 / review finding C5): the archive twin of `home_range_gate`
    // — before paying for the full rollup (`build_archive`'s `get_links_many` + `get_many` over
    // every member post), check whether page 1's OWN cached envelope already proves `page` is
    // out of range.
    if page > 1
        && let Some(pages) = archive_range_gate(cache, chrome.settings, term_path).await
        && page > pages
    {
        return Resolved::NotFound;
    }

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
        Ok(Some(archive)) => {
            match serde_json::to_vec(&archive) {
                Ok(bytes) => {
                    if let Err(e) = cache.fill(&key, bytes).await {
                        tracing::warn!(%term_path, page, error = %e, "term-archive prerender cache write-through failed; serving uncached render");
                    }
                }
                Err(e) => {
                    tracing::warn!(%term_path, page, error = %e, "could not serialize the term-archive envelope for the cache; serving uncached render");
                }
            }
            match compose_archive(theme, chrome, &archive).await {
                Ok(html) => Resolved::Found(html),
                Err(e) => Resolved::Error(e),
            }
        }
        // Out-of-range page: a 404 that is NEVER write-through-cached (`page`'s own key stays
        // empty). ARM the gate above for next time — same rationale as `arm_home_range_gate`.
        Ok(None) => {
            arm_archive_range_gate(
                store,
                cache,
                custom,
                chrome.taxonomies,
                chrome.settings,
                term_id,
                term_path,
            )
            .await;
            Resolved::NotFound
        }
        Err(e) => Resolved::Error(e.into()),
    }
}

/// The archive twin of [`home_range_gate`] (F4 / review finding C5): page 1's OWN cached
/// envelope at [`archive_cache_key`]`(term_path, 1)`, if present and current-shape, gives the
/// total page count for free (one blob read); `None` when it can't (never cached, or
/// stale/corrupt) — the caller falls through to the full rollup exactly as before this gate
/// existed.
pub(super) async fn archive_range_gate(
    cache: &RenderTicket,
    settings: &SiteSettings,
    term_path: &str,
) -> Option<usize> {
    let bytes = cache.get(&archive_cache_key(term_path, 1)).await.ok()?;
    let archive: CachedTermArchive = serde_json::from_slice(&bytes).ok()?;
    Some(total_pages(archive.total, settings.posts_per_page))
}

/// ARM [`archive_range_gate`] after an out-of-range archive-pagination miss (F4): build +
/// write-through page 1's OWN envelope at its OWN key, the archive twin of
/// [`arm_home_range_gate`]. Best-effort: any failure is logged and swallowed.
#[allow(clippy::too_many_arguments)]
pub(super) async fn arm_archive_range_gate(
    store: &Arc<dyn RhypeStore>,
    cache: &RenderTicket,
    custom: &dyn CustomBlockRenderer,
    taxonomies: &TaxonomySet,
    settings: &SiteSettings,
    term_id: u64,
    term_path: &str,
) {
    match build_archive(store, custom, taxonomies, settings, term_id, 1).await {
        Ok(Some(archive)) => match serde_json::to_vec(&archive) {
            Ok(bytes) => {
                if let Err(e) = cache.fill(&archive_cache_key(term_path, 1), bytes).await {
                    tracing::warn!(%term_path, error = %e, "arming the archive out-of-range gate: write-through failed");
                }
            }
            Err(e) => {
                tracing::warn!(%term_path, error = %e, "arming the archive out-of-range gate: could not serialize page 1");
            }
        },
        // Page 1 itself came back out of range — cannot happen in practice (page 1 always
        // builds; see `build_archive`'s own doc), but if it ever did there is nothing to arm.
        Ok(None) => {}
        Err(e) => {
            tracing::warn!(%term_path, error = %e, "arming the archive out-of-range gate: page 1 build failed");
        }
    }
}
