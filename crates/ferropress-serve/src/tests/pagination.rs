//! Pagination: /page/{n}, the shared pager, and posts_per_page evictions.

use super::*;
use crate::{Chrome, WidgetBoard};

// ---------------------------------------------------------------------------
// D2 pagination: /page/{n}, the shared pager, and posts_per_page widen-evict
// ---------------------------------------------------------------------------

/// Home page 2 serves the NEXT slice (not page 1's rows again), with a self-URL canonical
/// and a " — Page N" title suffix, write-through under the DEDICATED pagination key (never
/// `cache_key("/")`).
#[tokio::test]
async fn home_page_2_serves_the_next_slice_with_self_canonical_and_title() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, blobs, theme) = boot(tmp.path());
    for (slug, title) in [("p1", "Post One"), ("p2", "Post Two"), ("p3", "Post Three")] {
        seed_titled_post(&store, slug, title, Status::Published).await;
    }
    let mut settings = SiteSettings::defaults();
    settings.posts_per_page = 2;
    settings.url = "https://example.com".to_owned();

    let html = match serve_path(
        &store,
        &PrerenderCache::new(Arc::clone(&blobs)).begin_render(),
        &theme,
        &NoCustomBlocks,
        &Chrome {
            settings: &settings,
            authors: &AuthorDirectory::default(),
            menus: &crate::MenuSet::default(),
            index: &crate::ContentIndex::default(),
            comment_counts: &crate::CommentCounts::default(),
            taxonomies: &crate::TaxonomySet::default(),
            widgets: &WidgetBoard::default(),
            features: crate::Features::default(),
        },
        "/page/2",
    )
    .await
    {
        crate::Resolved::Found(h) => h,
        other => panic!("expected Found, got {other:?}"),
    };

    // Newest-first with an id-DESC tiebreak (none of these posts set published_at): p3, p2
    // land on page 1; p1 alone lands on page 2.
    assert!(
        html.contains("Post One"),
        "page 2 must show the 3rd-newest post; was:\n{html}"
    );
    assert!(
        !html.contains("Post Two") && !html.contains("Post Three"),
        "page 2 must not repeat page 1's rows; was:\n{html}"
    );
    assert!(
        html.contains("— Page 2"),
        "page_title must suffix Page N on n>=2; was:\n{html}"
    );
    assert!(
        html.contains("href=\"https:&#x2f;&#x2f;example.com&#x2f;page&#x2f;2\""),
        "canonical must be page 2's OWN self-URL, never page 1's; was:\n{html}"
    );

    let key = crate::home_page_cache_key(2);
    assert!(
        blobs.exists(&key).await.unwrap(),
        "page 2 must write-through under its OWN dedicated key"
    );
    assert!(
        !blobs.exists(&cache_key("/")).await.unwrap(),
        "page 2's miss must never populate page 1's key"
    );
}

/// The archive twin of [`home_page_2_serves_the_next_slice_with_self_canonical_and_title`].
#[tokio::test]
async fn archive_page_2_serves_the_next_slice_with_self_canonical_and_title() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, blobs, theme) = boot(tmp.path());
    let fiction_id = seed_term(&store, "category", "fiction", "Fiction").await;
    for (slug, title) in [("p1", "Post One"), ("p2", "Post Two"), ("p3", "Post Three")] {
        let id = seed_titled_post(&store, slug, title, Status::Published).await;
        link_term(&store, id, fiction_id).await;
    }
    let mut settings = SiteSettings::defaults();
    settings.posts_per_page = 2;
    settings.url = "https://example.com".to_owned();
    let taxonomies = crate::load_taxonomies(&store).await.unwrap();

    let html = match serve_path(
        &store,
        &PrerenderCache::new(Arc::clone(&blobs)).begin_render(),
        &theme,
        &NoCustomBlocks,
        &Chrome {
            settings: &settings,
            authors: &AuthorDirectory::default(),
            menus: &crate::MenuSet::default(),
            index: &crate::ContentIndex::default(),
            comment_counts: &crate::CommentCounts::default(),
            taxonomies: &taxonomies,
            widgets: &WidgetBoard::default(),
            features: crate::Features::default(),
        },
        "/category/fiction/page/2",
    )
    .await
    {
        crate::Resolved::Found(h) => h,
        other => panic!("expected Found, got {other:?}"),
    };

    assert!(html.contains("Post One"), "was:\n{html}");
    assert!(
        !html.contains("Post Two") && !html.contains("Post Three"),
        "was:\n{html}"
    );
    assert!(html.contains("— Page 2"), "was:\n{html}");
    assert!(
        html.contains(
            "href=\"https:&#x2f;&#x2f;example.com&#x2f;category&#x2f;fiction&#x2f;page&#x2f;2\""
        ),
        "canonical must be page 2's OWN self-URL, never page 1's; was:\n{html}"
    );

    let key = crate::archive_cache_key("category/fiction", 2);
    assert!(blobs.exists(&key).await.unwrap());
    assert!(
        !blobs
            .exists(&crate::archive_cache_key("category/fiction", 1))
            .await
            .unwrap(),
        "page 2's miss must never populate page 1's key"
    );
}

/// An out-of-range home page (past the last real page) is a 404 that is NEVER
/// write-through-cached — there is nothing to cache for a page that doesn't exist.
#[tokio::test]
async fn home_out_of_range_page_is_404_with_no_write_through() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, blobs, theme) = boot(tmp.path());
    seed_post(&store, SLUG, Status::Published).await; // 1 post; default posts_per_page = 10
    let settings = SiteSettings::defaults();

    let key = crate::home_page_cache_key(2);
    match serve_path(
        &store,
        &PrerenderCache::new(Arc::clone(&blobs)).begin_render(),
        &theme,
        &NoCustomBlocks,
        &Chrome {
            settings: &settings,
            authors: &AuthorDirectory::default(),
            menus: &crate::MenuSet::default(),
            index: &crate::ContentIndex::default(),
            comment_counts: &crate::CommentCounts::default(),
            taxonomies: &crate::TaxonomySet::default(),
            widgets: &WidgetBoard::default(),
            features: crate::Features::default(),
        },
        "/page/2",
    )
    .await
    {
        crate::Resolved::NotFound => {}
        other => panic!("expected NotFound, got {other:?}"),
    }
    assert!(
        !blobs.exists(&key).await.unwrap(),
        "an out-of-range page must never be write-through-cached"
    );
}

/// The archive twin of [`home_out_of_range_page_is_404_with_no_write_through`].
#[tokio::test]
async fn archive_out_of_range_page_is_404_with_no_write_through() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, blobs, theme) = boot(tmp.path());
    let fiction_id = seed_term(&store, "category", "fiction", "Fiction").await;
    let post = seed_post(&store, SLUG, Status::Published).await;
    link_term(&store, post, fiction_id).await;
    let taxonomies = crate::load_taxonomies(&store).await.unwrap();

    let key = crate::archive_cache_key("category/fiction", 2);
    match serve_path(
        &store,
        &PrerenderCache::new(Arc::clone(&blobs)).begin_render(),
        &theme,
        &NoCustomBlocks,
        &Chrome {
            settings: &SiteSettings::defaults(),
            authors: &AuthorDirectory::default(),
            menus: &crate::MenuSet::default(),
            index: &crate::ContentIndex::default(),
            comment_counts: &crate::CommentCounts::default(),
            taxonomies: &taxonomies,
            widgets: &WidgetBoard::default(),
            features: crate::Features::default(),
        },
        "/category/fiction/page/2",
    )
    .await
    {
        crate::Resolved::NotFound => {}
        other => panic!("expected NotFound, got {other:?}"),
    }
    assert!(!blobs.exists(&key).await.unwrap());
}

/// F4 (review finding C5): on a COLD cache (page 1 not yet cached either), an out-of-range
/// `/page/{n}` request still costs its full (unavoidable, first-time) scan — but it ARMS the
/// out-of-range gate by building + write-through-caching page 1's OWN envelope at its OWN
/// key, even though the out-of-range page itself is (correctly) never cached. A store-call
/// counter isn't available on the real `EmbeddedStore` this test drives, so the gate is
/// verified the way its own contract is externally observable: page 1's blob exists
/// afterward, and a SECOND (even wildly different) out-of-range probe gets the identical
/// NotFound outcome — now servable from that one cached blob alone.
#[tokio::test]
async fn out_of_range_home_page_arms_the_range_gate_on_a_cold_cache() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, blobs, theme) = boot(tmp.path());
    seed_post(&store, SLUG, Status::Published).await; // 1 post; default posts_per_page = 10

    let page1_key = cache_key("/");
    assert!(
        !blobs.exists(&page1_key).await.unwrap(),
        "page 1 must not be cached yet — a genuinely cold cache"
    );

    match serve_path(
        &store,
        &PrerenderCache::new(Arc::clone(&blobs)).begin_render(),
        &theme,
        &NoCustomBlocks,
        &Chrome {
            settings: &SiteSettings::defaults(),
            authors: &AuthorDirectory::default(),
            menus: &crate::MenuSet::default(),
            index: &crate::ContentIndex::default(),
            comment_counts: &crate::CommentCounts::default(),
            taxonomies: &crate::TaxonomySet::default(),
            widgets: &WidgetBoard::default(),
            features: crate::Features::default(),
        },
        "/page/2",
    )
    .await
    {
        crate::Resolved::NotFound => {}
        other => panic!("expected NotFound, got {other:?}"),
    }
    assert!(
        !blobs.exists(&crate::home_page_cache_key(2)).await.unwrap(),
        "the out-of-range page's own key must still never be write-through-cached"
    );
    assert!(
        blobs.exists(&page1_key).await.unwrap(),
        "page 1 must now be cached — the gate is armed by the first out-of-range miss"
    );

    // A second, even more wildly out-of-range probe: identical outcome, now resolvable from
    // the gate alone (no full scan needed to reach it).
    match serve_path(
        &store,
        &PrerenderCache::new(Arc::clone(&blobs)).begin_render(),
        &theme,
        &NoCustomBlocks,
        &Chrome {
            settings: &SiteSettings::defaults(),
            authors: &AuthorDirectory::default(),
            menus: &crate::MenuSet::default(),
            index: &crate::ContentIndex::default(),
            comment_counts: &crate::CommentCounts::default(),
            taxonomies: &crate::TaxonomySet::default(),
            widgets: &WidgetBoard::default(),
            features: crate::Features::default(),
        },
        "/page/999999",
    )
    .await
    {
        crate::Resolved::NotFound => {}
        other => panic!("expected NotFound, got {other:?}"),
    }
}

/// The archive twin of [`out_of_range_home_page_arms_the_range_gate_on_a_cold_cache`].
#[tokio::test]
async fn out_of_range_archive_page_arms_the_range_gate_on_a_cold_cache() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, blobs, theme) = boot(tmp.path());
    let fiction_id = seed_term(&store, "category", "fiction", "Fiction").await;
    let post = seed_post(&store, SLUG, Status::Published).await;
    link_term(&store, post, fiction_id).await;
    let taxonomies = crate::load_taxonomies(&store).await.unwrap();

    let page1_key = crate::archive_cache_key("category/fiction", 1);
    assert!(!blobs.exists(&page1_key).await.unwrap());

    match serve_path(
        &store,
        &PrerenderCache::new(Arc::clone(&blobs)).begin_render(),
        &theme,
        &NoCustomBlocks,
        &Chrome {
            settings: &SiteSettings::defaults(),
            authors: &AuthorDirectory::default(),
            menus: &crate::MenuSet::default(),
            index: &crate::ContentIndex::default(),
            comment_counts: &crate::CommentCounts::default(),
            taxonomies: &taxonomies,
            widgets: &WidgetBoard::default(),
            features: crate::Features::default(),
        },
        "/category/fiction/page/2",
    )
    .await
    {
        crate::Resolved::NotFound => {}
        other => panic!("expected NotFound, got {other:?}"),
    }
    assert!(
        !blobs
            .exists(&crate::archive_cache_key("category/fiction", 2))
            .await
            .unwrap(),
        "the out-of-range page's own key must still never be write-through-cached"
    );
    assert!(
        blobs.exists(&page1_key).await.unwrap(),
        "page 1 must now be cached — the gate is armed by the first out-of-range miss"
    );

    match serve_path(
        &store,
        &PrerenderCache::new(Arc::clone(&blobs)).begin_render(),
        &theme,
        &NoCustomBlocks,
        &Chrome {
            settings: &SiteSettings::defaults(),
            authors: &AuthorDirectory::default(),
            menus: &crate::MenuSet::default(),
            index: &crate::ContentIndex::default(),
            comment_counts: &crate::CommentCounts::default(),
            taxonomies: &taxonomies,
            widgets: &WidgetBoard::default(),
            features: crate::Features::default(),
        },
        "/category/fiction/page/999999",
    )
    .await
    {
        crate::Resolved::NotFound => {}
        other => panic!("expected NotFound, got {other:?}"),
    }
}

/// A REAL Page whose own materialized path happens to end in two segments that PARSE as a
/// pagination suffix (`docs/page/3`, with actual pages slugged "page" and "3" nested under
/// "docs") still serves as itself — claim-only-on-resolve: "docs" is not a taxonomy key, so
/// the syntactic parse is never consumed, and the FULL original path resolves as the page it
/// really is.
#[tokio::test]
async fn nested_page_shaped_like_a_pager_suffix_falls_through() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, blobs, theme) = boot(tmp.path());
    let docs = seed_page(&store, "docs", Status::Published, "Docs root.").await;
    let page_seg = seed_page(&store, "page", Status::Published, "The 'page' page.").await;
    link_parent(&store, page_seg, docs).await;
    let three = seed_page(&store, "3", Status::Published, "Docs entry three.").await;
    link_parent(&store, three, page_seg).await;
    crate::backfill_page_paths(&store)
        .await
        .expect("backfill page paths");

    let taxonomies = crate::load_taxonomies(&store).await.unwrap();
    let html = match serve_path(
        &store,
        &PrerenderCache::new(Arc::clone(&blobs)).begin_render(),
        &theme,
        &NoCustomBlocks,
        &Chrome {
            settings: &SiteSettings::defaults(),
            authors: &AuthorDirectory::default(),
            menus: &crate::MenuSet::default(),
            index: &crate::ContentIndex::default(),
            comment_counts: &crate::CommentCounts::default(),
            taxonomies: &taxonomies,
            widgets: &WidgetBoard::default(),
            features: crate::Features::default(),
        },
        "/docs/page/3",
    )
    .await
    {
        crate::Resolved::Found(h) => h,
        other => panic!("expected Found (the real page), got {other:?}"),
    };
    assert!(
        html.contains("Docs entry three."),
        "the real page at this exact path must serve, never 404 or be mistaken for a pager suffix; was:\n{html}"
    );
}

/// F2 (review finding C2): `strip_page_suffix` must accept ONLY the canonical decimal
/// spelling of a page number — a leading `+`, leading zeros, or any other non-canonical
/// spelling must be rejected entirely (falls through to the ordinary permalink lookup, which
/// 404s), never silently normalized to a 200 duplicate of the canonical URL.
#[test]
fn strip_page_suffix_rejects_non_canonical_spellings() {
    // Canonical spellings resolve normally.
    assert_eq!(content::strip_page_suffix("page/2"), Some(("", 2)));
    assert_eq!(
        content::strip_page_suffix("category/fiction/page/2"),
        Some(("category/fiction", 2))
    );
    assert_eq!(
        content::strip_page_suffix("page/18446744073709551615"),
        Some(("", usize::MAX)),
        "a huge but canonically-spelled page number must still parse"
    );

    // Non-canonical spellings of a real page number (n >= 2) must NOT match — a duplicate
    // spelling of a real page is not a pagination suffix at all here, it falls through.
    for path in [
        "page/02",
        "page/+2",
        "page/0000002",
        "category/fiction/page/+2",
    ] {
        assert_eq!(
            content::strip_page_suffix(path),
            None,
            "{path:?} is a non-canonical spelling and must not parse as a pagination suffix"
        );
    }

    // `n == 1` (canonical or not) is never a suffix here regardless — that's the HTTP layer's
    // dedicated `/page/1` -> bare 301 rule, not this syntactic parse.
    for path in ["page/1", "page/01", "page/+1"] {
        assert_eq!(content::strip_page_suffix(path), None);
    }

    // Not a pagination shape at all.
    assert_eq!(content::strip_page_suffix("about"), None);
    assert_eq!(content::strip_page_suffix("page/not-a-number"), None);
}

/// A static front page NEVER paginates — `/page/{n>=2}` is a 404 (nothing to paginate), not a
/// slice of the static page's own content.
#[tokio::test]
async fn static_front_page_2_is_404() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, blobs, theme) = boot(tmp.path());
    let page_id = seed_page(&store, "about", Status::Published, "About the Press body.").await;
    let mut settings = SiteSettings::defaults();
    settings.front_page_id = Some(page_id.0);

    let key = crate::home_page_cache_key(2);
    match serve_path(
        &store,
        &PrerenderCache::new(Arc::clone(&blobs)).begin_render(),
        &theme,
        &NoCustomBlocks,
        &Chrome {
            settings: &settings,
            authors: &AuthorDirectory::default(),
            menus: &crate::MenuSet::default(),
            index: &crate::ContentIndex::default(),
            comment_counts: &crate::CommentCounts::default(),
            taxonomies: &crate::TaxonomySet::default(),
            widgets: &WidgetBoard::default(),
            features: crate::Features::default(),
        },
        "/page/2",
    )
    .await
    {
        crate::Resolved::NotFound => {}
        other => panic!("a static front must never paginate; expected NotFound, got {other:?}"),
    }
    assert!(!blobs.exists(&key).await.unwrap());
}

/// `reading.posts_per_page` moves EVERY paginated listing's boundaries — home pages beyond 1
/// AND every term archive (both slice on this same live value) — so its change must evict
/// both subtrees, not just page 1's own key.
#[tokio::test]
async fn posts_per_page_change_evicts_home_pagination_and_term_archives() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, blobs, _theme) = boot(tmp.path());
    seed_term(&store, "category", "fiction", "Fiction").await;

    let front_key = cache_key("/");
    let home_p2_key = crate::home_page_cache_key(2);
    let archive_p1_key = crate::archive_cache_key("category/fiction", 1);
    let archive_p2_key = crate::archive_cache_key("category/fiction", 2);
    for key in [&front_key, &home_p2_key, &archive_p1_key, &archive_p2_key] {
        blobs.put(key, b"cached".to_vec()).await.unwrap();
    }

    let settings = SiteSettings::defaults();
    let engine = ServeEngine::new(
        Arc::clone(&store),
        Arc::clone(&blobs),
        Arc::new(NoCustomBlocks),
    )
    .with_settings(SettingsHandle::new(settings));
    engine
        .apply_change(&setting_change_with_key(
            ChangeKind::Update,
            "reading.posts_per_page",
        ))
        .await
        .expect("apply posts_per_page change");

    for key in [&front_key, &home_p2_key, &archive_p1_key, &archive_p2_key] {
        assert!(
            !blobs.exists(key).await.unwrap(),
            "reading.posts_per_page must evict {key:?} (every boundary moves)"
        );
    }
}

/// A `show_on_front`/`page_on_front` change reshapes ONLY what page 1 shows — it must evict
/// home pagination (any previously-cached later page could now be meaningless) but must NOT
/// touch term archives, which don't depend on the front's configuration at all.
#[tokio::test]
async fn show_on_front_change_evicts_home_pagination_but_not_archives() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, blobs, _theme) = boot(tmp.path());
    seed_term(&store, "category", "fiction", "Fiction").await;

    let home_p2_key = crate::home_page_cache_key(2);
    let archive_p1_key = crate::archive_cache_key("category/fiction", 1);
    for key in [&home_p2_key, &archive_p1_key] {
        blobs.put(key, b"cached".to_vec()).await.unwrap();
    }

    let settings = SiteSettings::defaults();
    let engine = ServeEngine::new(
        Arc::clone(&store),
        Arc::clone(&blobs),
        Arc::new(NoCustomBlocks),
    )
    .with_settings(SettingsHandle::new(settings));
    engine
        .apply_change(&setting_change_with_key(
            ChangeKind::Update,
            "reading.show_on_front",
        ))
        .await
        .expect("apply show_on_front change");

    assert!(
        !blobs.exists(&home_p2_key).await.unwrap(),
        "show_on_front must evict home pagination"
    );
    assert!(
        blobs.exists(&archive_p1_key).await.unwrap(),
        "show_on_front must NOT touch term archives — they don't depend on the front's config"
    );
}

/// A published-Post change re-slices EVERY home page boundary (a post joining/leaving the
/// galley shifts what every later page shows), so it must evict home pagination ALONGSIDE the
/// existing front-key + term-archive evictions.
#[tokio::test]
async fn a_post_change_evicts_home_pagination_prefix() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, blobs, _theme) = boot(tmp.path());
    let id = seed_post(&store, SLUG, Status::Published).await;

    let home_p2_key = crate::home_page_cache_key(2);
    blobs.put(&home_p2_key, b"cached".to_vec()).await.unwrap();

    let engine = ServeEngine::new(
        Arc::clone(&store),
        Arc::clone(&blobs),
        Arc::new(NoCustomBlocks),
    );
    engine
        .apply_change(&change(ChangeKind::Update, id))
        .await
        .expect("post change applies");

    assert!(
        !blobs.exists(&home_p2_key).await.unwrap(),
        "a post change must evict home pagination — it re-slices every boundary"
    );
}

/// A pre-D2 `CachedFront::Galley` blob (the OLD tuple-variant shape, serialized as a bare
/// JSON array rather than `{rows, total, page}`) fails the new shape under
/// `deny_unknown_fields`/the struct-variant tag and self-heals via the SAME
/// re-render-on-first-access path every other envelope format change uses — never a 500, never
/// stale/wrong content.
#[tokio::test]
async fn old_tuple_variant_galley_blob_self_heals() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, blobs, theme) = boot(tmp.path());
    seed_post(&store, SLUG, Status::Published).await;

    let home_key = cache_key("/");
    // The OLD (pre-D2) shape: `CachedFront::Galley` as a bare array of rows, no total/page.
    let legacy = serde_json::json!({ "Galley": [] });
    blobs
        .put(&home_key, serde_json::to_vec(&legacy).unwrap())
        .await
        .unwrap();

    let html = match serve_path(
        &store,
        &PrerenderCache::new(Arc::clone(&blobs)).begin_render(),
        &theme,
        &NoCustomBlocks,
        &Chrome {
            settings: &SiteSettings::defaults(),
            authors: &AuthorDirectory::default(),
            menus: &crate::MenuSet::default(),
            index: &crate::ContentIndex::default(),
            comment_counts: &crate::CommentCounts::default(),
            taxonomies: &crate::TaxonomySet::default(),
            widgets: &WidgetBoard::default(),
            features: crate::Features::default(),
        },
        "/",
    )
    .await
    {
        crate::Resolved::Found(h) => h,
        other => panic!("a legacy-shape blob must self-heal to a fresh render, got {other:?}"),
    };
    assert!(
        html.contains("Hello World"),
        "the self-healed render must show the real (live) post, not the stale empty legacy blob; was:\n{html}"
    );

    // The cache now holds the CURRENT shape.
    let healed: crate::content::CachedFront =
        serde_json::from_slice(&blobs.get(&home_key).await.unwrap())
            .expect("the self-heal write-through must be the CURRENT CachedFront shape");
    match healed {
        crate::content::CachedFront::Galley { rows, page, .. } => {
            assert_eq!(rows.len(), 1);
            assert_eq!(page, 1);
        }
        other => panic!("expected Galley, got {other:?}"),
    }
}

/// The built-in theme's pager markup carries the D3 endless-scroll loader's stable hooks:
/// `data-fp-rows` on the post-list container, `data-fp-pager` on the pager `<nav>`, and
/// `data-fp-next` on the OLDER link specifically (the loader's fetch target).
#[tokio::test]
async fn pager_hooks_present_in_built_in_theme_markup() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, blobs, theme) = boot(tmp.path());
    for slug in ["p1", "p2", "p3"] {
        seed_post(&store, slug, Status::Published).await;
    }
    let mut settings = SiteSettings::defaults();
    settings.posts_per_page = 2;

    let html = match serve_path(
        &store,
        &PrerenderCache::new(Arc::clone(&blobs)).begin_render(),
        &theme,
        &NoCustomBlocks,
        &Chrome {
            settings: &settings,
            authors: &AuthorDirectory::default(),
            menus: &crate::MenuSet::default(),
            index: &crate::ContentIndex::default(),
            comment_counts: &crate::CommentCounts::default(),
            taxonomies: &crate::TaxonomySet::default(),
            widgets: &WidgetBoard::default(),
            features: crate::Features::default(),
        },
        "/",
    )
    .await
    {
        crate::Resolved::Found(h) => h,
        other => panic!("expected Found, got {other:?}"),
    };

    // The D3 endless-scroll SCRIPT (shared chrome, present on every page) also mentions all
    // three hook names as CSS-attribute selectors (`querySelector('[data-fp-rows]')` etc.), so
    // a bare `contains("data-fp-rows")` would pass even if the real markup never rendered the
    // attribute — vacuous in the SAME way the D2 aria_current tests were. Check for the actual
    // rendered attribute instead: as a boolean HTML attribute it is always immediately followed
    // by `>` (the closing bracket), which the script's `[data-fp-rows]` selector text never is.
    assert!(
        html.contains("data-fp-rows>"),
        "the post-list container must carry the D3 rows hook; was:\n{html}"
    );
    assert!(
        html.contains("data-fp-pager>"),
        "the pager nav must carry the D3 pager hook; was:\n{html}"
    );
    assert!(
        html.contains("data-fp-next>"),
        "the older/next link must carry the D3 fetch-target hook; was:\n{html}"
    );
}
