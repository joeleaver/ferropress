//! Home-page caching: read-through, hits, and evictions.

use super::*;
use crate::{Chrome, WidgetBoard};

// --- Home-page caching (track 3a) --------------------------------------------
//
// `/` is now a first-class cache entry: a `CachedFront` envelope (a static Page or the
// latest-posts galley), built + write-through on a read miss, and EVICTED by the regen loop
// when a content/settings change can reshape it (never eagerly rebuilt — the read path is the
// sole populator). These tests drive the real store + blob backends.

/// On a cache MISS for `/`, `serve_front` builds the galley, composes it live, AND populates
/// the cache with a `CachedFront::Galley` envelope carrying content-stable rows (raw
/// `published_at` + author id — never the formatted dateline or resolved name).
#[tokio::test]
async fn serve_front_galley_read_through_populates_cache() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, blobs, theme) = boot(tmp.path());
    seed_post(&store, "post-a", Status::Published).await;
    seed_post(&store, "post-b", Status::Published).await;

    let home_key = cache_key("/");
    assert!(
        !blobs.exists(&home_key).await.unwrap(),
        "home cache starts empty"
    );

    let served = match serve_path(
        &store,
        &PrerenderCache::new(Arc::clone(&blobs)).begin_render(),
        &theme,
        &NoCustomBlocks,
        &Chrome {
            now: 0,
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
        other => panic!("expected Found (galley), got {other:?}"),
    };
    assert!(
        served.contains("Latest from the galley"),
        "the galley rendered: {served}"
    );
    assert!(
        served.contains("Hello World"),
        "the galley lists the published posts: {served}"
    );

    let front: crate::content::CachedFront = serde_json::from_slice(
        &blobs
            .get(&home_key)
            .await
            .expect("home cache populated on a read-through miss"),
    )
    .expect("the home cache holds a CachedFront envelope, not composed HTML");
    match front {
        crate::content::CachedFront::Galley { rows, page, .. } => {
            assert_eq!(
                rows.len(),
                2,
                "both published posts are in the galley envelope"
            );
            assert!(
                rows.iter().all(|r| r.title == "Hello World"),
                "rows carry content-stable titles"
            );
            assert_eq!(page, 1);
        }
        other => panic!("expected a Galley envelope, got {other:?}"),
    }
}

/// A cache HIT for `/` composes from the STORED `CachedFront` — no galley re-scan. The
/// sentinel row is not in the store, so its presence in the response can only come from the
/// cache; a real published post's title must be ABSENT (the store was never scanned).
#[tokio::test]
async fn serve_front_cache_hit_composes_from_stored_galley() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, blobs, theme) = boot(tmp.path());
    // A real published post, so a MISS would render "Hello World" — making the sentinel the
    // only way the assertions pass if the cache is genuinely consulted.
    seed_post(&store, "real", Status::Published).await;

    let home_key = cache_key("/");
    const SENTINEL: &str = "SENTINEL GALLEY ROW STRAIGHT FROM THE ENVELOPE";
    let front = crate::content::CachedFront::Galley {
        rows: vec![crate::content::CachedHomePost {
            id: 1,
            title: SENTINEL.to_owned(),
            url: "/sentinel".to_owned(),
            own_excerpt: String::new(),
            summary_head: String::new(),
            body: String::new(),
            lead: String::new(),
            has_more: false,
            more_text: None,
            body_format: crate::content::BODY_FORMAT,
            published_at: None,
            author_id: None,
            term_ids: Vec::new(),
            featured: None,
            comments_open: true,
        }],
        total: 1,
        page: 1,
    };
    blobs
        .put(&home_key, serde_json::to_vec(&front).unwrap())
        .await
        .expect("seed the home cache entry");

    match serve_path(
        &store,
        &PrerenderCache::new(Arc::clone(&blobs)).begin_render(),
        &theme,
        &NoCustomBlocks,
        &Chrome {
            now: 0,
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
        crate::Resolved::Found(h) => {
            assert!(
                h.contains(SENTINEL),
                "the served galley must come from the cached envelope: {h}"
            );
            assert!(
                !h.contains("Hello World"),
                "a cache hit must NOT re-scan the store for posts: {h}"
            );
        }
        other => panic!("expected Found (cache hit), got {other:?}"),
    }
}

/// With a static front page configured, the site root caches a `CachedFront::Static` and a
/// later request serves it FROM the cache. Proven by unpublishing the page in the store AFTER
/// caching (without driving the regen loop): a live render would fall back to the galley, but
/// the cache hit still serves the page body.
#[tokio::test]
async fn serve_front_static_read_through_then_hit() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, blobs, theme) = boot(tmp.path());

    let page_id = seed_page(&store, "about", Status::Published, "About the Press body.").await;
    seed_post(&store, "a-post", Status::Published).await; // galley would have content if hit
    seed_setting(&store, "reading.show_on_front", "\"page\"").await;
    seed_setting(&store, "reading.page_on_front", &page_id.0.to_string()).await;
    let settings = crate::settings::load_site_settings(&store).await.unwrap();

    let home_key = cache_key("/");

    // MISS -> a Static envelope is cached.
    match serve_path(
        &store,
        &PrerenderCache::new(Arc::clone(&blobs)).begin_render(),
        &theme,
        &NoCustomBlocks,
        &Chrome {
            now: 0,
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
        crate::Resolved::Found(h) => assert!(
            h.contains("About the Press body."),
            "the static front page rendered: {h}"
        ),
        other => panic!("expected Found (static front), got {other:?}"),
    }
    let front: crate::content::CachedFront =
        serde_json::from_slice(&blobs.get(&home_key).await.unwrap()).unwrap();
    assert!(
        matches!(front, crate::content::CachedFront::Static(_)),
        "the home cache holds a Static envelope"
    );

    // Unpublish the page WITHOUT the regen loop: a live render would now fall back to the
    // galley, but the cache HIT still serves the page body -> proves `/` is served cached.
    let mut patch: HashMap<String, Value> = HashMap::new();
    patch.insert(
        "status".to_owned(),
        Value::String(Status::Draft.as_str().to_owned()),
    );
    store
        .update(&TypeName::from(PAGE_TYPE), page_id, patch)
        .await
        .unwrap();

    match serve_path(
        &store,
        &PrerenderCache::new(Arc::clone(&blobs)).begin_render(),
        &theme,
        &NoCustomBlocks,
        &Chrome {
            now: 0,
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
        crate::Resolved::Found(h) => {
            assert!(
                h.contains("About the Press body."),
                "the cached static front is served on a HIT: {h}"
            );
            assert!(
                !h.contains("Latest from the galley"),
                "a cache hit must not fall back to a live galley: {h}"
            );
        }
        other => panic!("expected Found (cache hit), got {other:?}"),
    }
}

/// Publishing a new post reshapes the cached front page and its pagination: the new post
/// leads `/`, and the post it displaced moves to `/page/2`. Both pages a reader saw before
/// are replaced, not served stale.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_new_post_leads_the_cached_front_page_and_pushes_the_rest_down() {
    let mut site = super::live_site::LiveSite::new();
    seed_setting(&site.store, "reading.posts_per_page", "1").await;
    seed_titled_post(&site.store, "older", "Older", Status::Published).await;
    site.start().await;

    let home = site.html("/").await;
    assert!(
        home.contains(&super::live_site::row_link("/older", "Older")),
        "front page:\n{home}"
    );
    assert!(
        matches!(site.serve("/page/2").await, crate::Resolved::NotFound),
        "one post fills one page"
    );
    assert!(
        site.blobs.get(&cache_key("/")).await.is_ok(),
        "the front page is cached"
    );

    // The admin's create: the post, then its settling write.
    let newer = seed_titled_post(&site.store, "newer", "Newer", Status::Published).await;
    site.update(
        POST_TYPE,
        newer,
        vec![("updated_at", Value::DateTime(1_700_000_000_000))],
    )
    .await;

    let home = site
        .html_once("/", "the front page leads with the new post", |html| {
            html.contains(&super::live_site::row_link("/newer", "Newer"))
        })
        .await;
    assert!(
        !home.contains("&#x2f;older"),
        "the displaced post left page 1:\n{home}"
    );
    let second = site.html("/page/2").await;
    assert!(
        second.contains(&super::live_site::row_link("/older", "Older")),
        "the displaced post moved to page 2:\n{second}"
    );
}

/// Editing the configured static front page replaces the cached `/`: the reader gets the
/// new body. Editing any other page leaves `/` cached byte for byte (pages never appear in
/// the galley), so it costs no rebuild.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn editing_the_static_front_page_replaces_the_cached_front_page() {
    let mut site = super::live_site::LiveSite::new();
    let front_id = seed_page(&site.store, "home-page", Status::Published, "Front body.").await;
    let other_id = seed_page(&site.store, "other", Status::Published, "Other body.").await;
    // The admin materializes every page's `path`, which keys its permalink.
    for (id, path) in [(front_id, "home-page"), (other_id, "other")] {
        site.update(
            PAGE_TYPE,
            id,
            vec![("path", Value::String(path.to_owned()))],
        )
        .await;
    }
    seed_setting(&site.store, "reading.show_on_front", "\"page\"").await;
    seed_setting(
        &site.store,
        "reading.page_on_front",
        &front_id.0.to_string(),
    )
    .await;
    site.start().await;

    let home_key = cache_key("/");
    assert!(site.html("/").await.contains("Front body."));
    let cached_front = site
        .blobs
        .get(&home_key)
        .await
        .expect("the front page is cached");

    // Another page's edit, then the front page's: once the second is served, the first
    // has been applied too (the feed is ordered).
    site.update(
        PAGE_TYPE,
        other_id,
        vec![("block_tree", super::live_site::paragraph("Other, edited."))],
    )
    .await;
    let other = site
        .html_once("/other", "the other page shows its edit", |html| {
            html.contains("Other, edited.")
        })
        .await;
    assert!(!other.contains("Other body."));
    assert_eq!(
        site.blobs.get(&home_key).await.expect("still cached"),
        cached_front,
        "a non-front page edit must leave the cached front page alone"
    );

    site.update(
        PAGE_TYPE,
        front_id,
        vec![("block_tree", super::live_site::paragraph("Front, edited."))],
    )
    .await;
    let home = site
        .html_once("/", "the front page shows its edit", |html| {
            html.contains("Front, edited.")
        })
        .await;
    assert!(!home.contains("Front body."), "front page:\n{home}");
}

/// A chrome-only Setting change (`site.title`) refreshes the live snapshot but does NOT bust
/// the home cache — chrome composes live. A front-shaping Setting change
/// (`reading.posts_per_page`) evicts `/` so the next request rebuilds it. This is the
/// settings dimension the design's "settings compose live, no page regen" invariant hinges on.
#[tokio::test]
async fn setting_change_evicts_home_only_for_front_shaping_keys() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, blobs, theme) = boot(tmp.path());
    seed_post(&store, SLUG, Status::Published).await;

    let settings = SiteSettings::defaults();
    let handle = SettingsHandle::new(settings.clone());
    let engine = ServeEngine::new(
        Arc::clone(&store),
        Arc::clone(&blobs),
        Arc::new(NoCustomBlocks),
    )
    .with_settings(handle.clone());

    let home_key = cache_key("/");
    let _ = serve_path(
        &store,
        &engine.prerender_cache().begin_render(),
        &theme,
        &NoCustomBlocks,
        &Chrome {
            now: 0,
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
    .await;
    assert!(blobs.exists(&home_key).await.unwrap(), "home cache warmed");

    // Chrome key -> snapshot refreshes, cache untouched.
    seed_setting(&store, "site.title", "\"Live Title\"").await;
    engine
        .apply_change(&setting_change_with_key(ChangeKind::Update, "site.title"))
        .await
        .expect("chrome setting refresh");
    assert_eq!(
        handle.current().title,
        "Live Title",
        "the snapshot refreshed"
    );
    assert!(
        blobs.exists(&home_key).await.unwrap(),
        "a chrome setting must NOT bust the home cache"
    );

    // Front-shaping key -> evict.
    engine
        .apply_change(&setting_change_with_key(
            ChangeKind::Update,
            "reading.posts_per_page",
        ))
        .await
        .expect("front-shaping setting");
    assert!(
        !blobs.exists(&home_key).await.unwrap(),
        "a reading.* front-shaping setting must evict the home cache"
    );
}

/// THE home-page byline guarantee: the galley byline resolves LIVE from the author directory,
/// so renaming the author reflects on the ALREADY-CACHED `/` with NO regeneration — the
/// cached envelope stores only the author id. The single-page proof does not cover `/`.
#[tokio::test]
async fn home_galley_byline_stays_live_on_cached_front_without_regen() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, blobs, theme) = boot(tmp.path());

    let user_id = seed_user(&store, "user-ada", "Ada Lovelace").await;
    let post_id = seed_post(&store, SLUG, Status::Published).await;
    link_author(&store, post_id, user_id).await;

    let home_key = cache_key("/");
    let settings = SiteSettings::defaults();

    // First render (a MISS): byline present, envelope caches the id (not the name).
    let dir1 = crate::authors::load_author_directory(&store).await.unwrap();
    let html1 = match serve_path(
        &store,
        &PrerenderCache::new(Arc::clone(&blobs)).begin_render(),
        &theme,
        &NoCustomBlocks,
        &Chrome {
            now: 0,
            settings: &settings,
            authors: &dir1,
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
    assert!(
        html1.contains("Ada Lovelace"),
        "the galley byline is present: {html1}"
    );
    let envelope_bytes = blobs.get(&home_key).await.unwrap();
    let front: crate::content::CachedFront = serde_json::from_slice(&envelope_bytes).unwrap();
    match &front {
        crate::content::CachedFront::Galley { rows, .. } => assert_eq!(
            rows[0].author_id,
            Some(user_id.0),
            "the envelope caches the author id, not the name"
        ),
        other => panic!("expected Galley, got {other:?}"),
    }

    // Rename the author; rebuild the directory as the feed refresh would.
    let mut patch: HashMap<String, Value> = HashMap::new();
    patch.insert(
        "display_name".to_owned(),
        Value::String("Ada, Countess of Lovelace".to_owned()),
    );
    store
        .update(&TypeName::from(USER_TYPE), user_id, patch)
        .await
        .unwrap();
    let dir2 = crate::authors::load_author_directory(&store).await.unwrap();

    // Render AGAIN — a cache HIT: the byline reflects the NEW name, purely from the directory.
    let html2 = match serve_path(
        &store,
        &PrerenderCache::new(Arc::clone(&blobs)).begin_render(),
        &theme,
        &NoCustomBlocks,
        &Chrome {
            now: 0,
            settings: &settings,
            authors: &dir2,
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
    assert!(
        html2.contains("Ada, Countess of Lovelace"),
        "the renamed byline shows live from the directory: {html2}"
    );
    assert!(
        !html2.contains("Ada Lovelace"),
        "the stale name is gone: {html2}"
    );

    // Prove NO regeneration: the cached envelope is byte-for-byte unchanged.
    assert_eq!(
        blobs.get(&home_key).await.unwrap(),
        envelope_bytes,
        "the byline changed with NO `/` regeneration — the cached envelope is unchanged"
    );
}

/// A corrupt / non-`CachedFront` entry at the home key is rejected (treated as a miss) and
/// `serve_front` re-renders live + write-throughs the current format — the home cache
/// self-heals on first access, mirroring the single-page envelope self-heal.
#[tokio::test]
async fn corrupt_home_cache_entry_is_rejected_and_self_heals() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, blobs, theme) = boot(tmp.path());
    seed_post(&store, SLUG, Status::Published).await;

    let home_key = cache_key("/");
    // A blob that is not a CachedFront envelope (e.g. legacy raw HTML or garbage).
    blobs
        .put(&home_key, b"<html>not an envelope</html>".to_vec())
        .await
        .expect("seed a corrupt home entry");

    let html = match serve_path(
        &store,
        &PrerenderCache::new(Arc::clone(&blobs)).begin_render(),
        &theme,
        &NoCustomBlocks,
        &Chrome {
            now: 0,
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
        other => panic!("expected Found (self-heal), got {other:?}"),
    };
    assert!(
        html.contains("Latest from the galley"),
        "the galley re-rendered live: {html}"
    );
    // The cache now holds a valid CachedFront (self-healed to the current format).
    let _: crate::content::CachedFront =
        serde_json::from_slice(&blobs.get(&home_key).await.unwrap())
            .expect("the home cache self-healed to a CachedFront envelope");
}

/// Deleting a post evicts the home cache even when the Delete change carries NO slug — the
/// home invalidation runs BEFORE the slug-dependent permalink handling, so a slug-less delete
/// cannot strand `/` showing a post that no longer exists.
#[tokio::test]
async fn delete_evicts_home_even_without_a_slug_on_the_change() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, blobs, theme) = boot(tmp.path());
    let id = seed_post(&store, SLUG, Status::Published).await;

    let settings = SiteSettings::defaults();
    let engine = ServeEngine::new(
        Arc::clone(&store),
        Arc::clone(&blobs),
        Arc::new(NoCustomBlocks),
    )
    .with_settings(SettingsHandle::new(settings.clone()));

    let home_key = cache_key("/");
    let _ = serve_path(
        &store,
        &engine.prerender_cache().begin_render(),
        &theme,
        &NoCustomBlocks,
        &Chrome {
            now: 0,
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
    .await;
    assert!(blobs.exists(&home_key).await.unwrap(), "home cache warmed");

    // A Delete with NO fields (no slug): the home eviction must still fire.
    let del = Change {
        version: 2,
        kind: ChangeKind::Delete,
        type_name: TypeName::from(POST_TYPE),
        object_id: id,
        fields: None,
        origin: None,
    };
    engine
        .apply_change(&del)
        .await
        .expect("apply a slug-less delete");
    assert!(
        !blobs.exists(&home_key).await.unwrap(),
        "a slug-less post delete must still evict the home cache"
    );
}
