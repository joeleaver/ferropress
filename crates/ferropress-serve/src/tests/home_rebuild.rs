//! Home-page cache keys, rebuilds after eviction, and drift self-healing.

use super::*;
use crate::{Chrome, WidgetBoard};

/// The front page (empty slug) and a permalink whose slug is literally `index` (or a nested
/// slug) must NOT share a cache key. Before the two-namespace scheme both mapped to
/// `prerender/index.html`, silently defeating each other's cache — this pins the split.
#[test]
fn front_page_and_index_slug_do_not_share_a_cache_key() {
    let home = cache_key("/");
    let index = cache_key("/index");
    assert_ne!(
        home, index,
        "the home page and a slug-'index' permalink must use distinct keys"
    );
    assert!(
        home.0.contains("/listing/"),
        "the front page lives under the reserved listing namespace: {}",
        home.0
    );
    assert!(
        index.0.contains("/permalink/"),
        "a permalink lives under the permalink namespace: {}",
        index.0
    );
    // A nested slug cannot escape into the listing subtree either.
    assert_ne!(cache_key("/listing/index"), home);
    // The root's trailing-slash variants all resolve to the one listing key.
    assert_eq!(cache_key("/"), cache_key("///"));
}

/// The `setting_reshapes_front` classifier that gates home eviction: all three front-shaping
/// `reading.*` keys evict; other settings (incl. non-front `reading.*` keys) do not; a change
/// carrying no key evicts conservatively. Guards the exact regression the reviewer named — a
/// dropped key from the match would silently stop evicting `/` on a static-vs-galley flip.
#[test]
fn setting_reshapes_front_classifies_every_key() {
    for key in [
        "reading.posts_per_page",
        "reading.show_on_front",
        "reading.page_on_front",
    ] {
        assert!(
            crate::setting_reshapes_front(&setting_change_with_key(ChangeKind::Update, key)),
            "{key} must reshape the front page and evict /"
        );
    }
    for key in [
        "site.title",
        "site.timezone",
        "reading.feed_items",
        "reading.search_engine_visible",
    ] {
        assert!(
            !crate::setting_reshapes_front(&setting_change_with_key(ChangeKind::Update, key)),
            "{key} composes live and must NOT bust the home cache"
        );
    }
    // A Setting change whose fields carry no `key` evicts conservatively.
    let no_key = Change {
        version: 1,
        kind: ChangeKind::Update,
        type_name: TypeName::from(SETTING_TYPE),
        object_id: ObjectId(0),
        fields: None,
        origin: None,
    };
    assert!(
        crate::setting_reshapes_front(&no_key),
        "a keyless setting change must evict conservatively"
    );
}

/// After a `reading.posts_per_page` change evicts `/`, the next request REBUILDS the galley
/// honoring the NEW cap — proving the evict→rebuild loop reflects the change, not just that
/// the entry was deleted.
#[tokio::test]
async fn home_rebuild_honors_new_posts_per_page_after_eviction() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, blobs, theme) = boot(tmp.path());
    for slug in ["p-a", "p-b", "p-c"] {
        seed_post(&store, slug, Status::Published).await;
    }

    let settings0 = SiteSettings::defaults(); // posts_per_page = 10
    let engine = ServeEngine::new(
        Arc::clone(&store),
        Arc::clone(&blobs),
        Arc::new(NoCustomBlocks),
    )
    .with_settings(SettingsHandle::new(settings0.clone()));

    let home_key = cache_key("/");
    // Warm at the default cap: all three posts.
    let _ = serve_path(
        &store,
        &engine.prerender_cache().begin_render(),
        &theme,
        &NoCustomBlocks,
        &Chrome {
            now: 0,
            settings: &settings0,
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
    let front0: crate::content::CachedFront =
        serde_json::from_slice(&blobs.get(&home_key).await.unwrap()).unwrap();
    match front0 {
        crate::content::CachedFront::Galley { rows, .. } => assert_eq!(rows.len(), 3),
        other => panic!("expected Galley, got {other:?}"),
    }

    // Lower the cap in the store, then apply the setting change (evicts `/`).
    seed_setting(&store, "reading.posts_per_page", "2").await;
    engine
        .apply_change(&setting_change_with_key(
            ChangeKind::Update,
            "reading.posts_per_page",
        ))
        .await
        .expect("apply posts_per_page change");
    assert!(
        !blobs.exists(&home_key).await.unwrap(),
        "the reading.posts_per_page change must evict /"
    );

    // Re-read with the reloaded settings: the rebuilt galley honors the new cap of 2.
    let settings1 = crate::settings::load_site_settings(&store).await.unwrap();
    assert_eq!(settings1.posts_per_page, 2);
    let _ = serve_path(
        &store,
        &engine.prerender_cache().begin_render(),
        &theme,
        &NoCustomBlocks,
        &Chrome {
            now: 0,
            settings: &settings1,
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
    let front1: crate::content::CachedFront =
        serde_json::from_slice(&blobs.get(&home_key).await.unwrap()).unwrap();
    match front1 {
        crate::content::CachedFront::Galley { rows, .. } => assert_eq!(
            rows.len(),
            2,
            "the rebuilt galley must honor the new posts_per_page cap"
        ),
        other => panic!("expected Galley, got {other:?}"),
    }
}

/// After editing the configured static front page and applying its change (which evicts `/`),
/// the next request rebuilds `/` with the NEW page body — the static analogue of the galley
/// rebuild test.
#[tokio::test]
async fn home_rebuild_reflects_edited_static_front_after_eviction() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, blobs, theme) = boot(tmp.path());

    let page_id = seed_page(&store, "home-page", Status::Published, "Original body.").await;
    seed_setting(&store, "reading.show_on_front", "\"page\"").await;
    seed_setting(&store, "reading.page_on_front", &page_id.0.to_string()).await;
    let settings = crate::settings::load_site_settings(&store).await.unwrap();

    let engine = ServeEngine::new(
        Arc::clone(&store),
        Arc::clone(&blobs),
        Arc::new(NoCustomBlocks),
    )
    .with_settings(SettingsHandle::new(settings.clone()));

    let home_key = cache_key("/");
    // Warm the Static front.
    match serve_path(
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
    .await
    {
        crate::Resolved::Found(h) => assert!(h.contains("Original body."), "{h}"),
        other => panic!("expected Found, got {other:?}"),
    }

    // Edit the page body in the store.
    let updated = BlockTree::from_blocks(vec![Block {
        uid: "01J0000000000000000000PAGE".to_owned(),
        kind: BlockKind::Paragraph {
            runs: vec![InlineRun {
                text: "Updated body.".to_owned(),
                marks: Vec::new(),
                href: None,
                new_window: false,
                color: None,
            }],
            align: None,
            font_size: None,
        },
        children: Vec::new(),
        style: None,
    }]);
    let mut patch: HashMap<String, Value> = HashMap::new();
    patch.insert(
        "block_tree".to_owned(),
        Value::Json(updated.to_json_value().unwrap()),
    );
    store
        .update(&TypeName::from(PAGE_TYPE), page_id, patch)
        .await
        .unwrap();

    // The page change evicts `/` (object id == configured front page).
    engine
        .apply_change(&change_of(ChangeKind::Update, PAGE_TYPE, page_id.0, 2))
        .await
        .expect("apply front-page edit");
    assert!(
        !blobs.exists(&home_key).await.unwrap(),
        "editing the configured static front page must evict /"
    );

    // Re-read: the rebuilt static front shows the new body.
    match serve_path(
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
    .await
    {
        crate::Resolved::Found(h) => {
            assert!(h.contains("Updated body."), "the new body is served: {h}");
            assert!(!h.contains("Original body."), "the old body is gone: {h}");
        }
        other => panic!("expected Found, got {other:?}"),
    }
}

/// Structurally-drifted (valid-JSON-but-wrong-shape) home envelopes are rejected and
/// self-heal — not just non-JSON garbage. Covers the invariants the design leans on: an
/// unknown variant tag, a galley row with a stray field (`deny_unknown_fields`), and a
/// `Static` wrapping a legacy `CachedPage` that carries a baked `author` name.
#[tokio::test]
async fn structurally_drifted_home_envelope_is_rejected_and_self_heals() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, blobs, theme) = boot(tmp.path());
    seed_post(&store, SLUG, Status::Published).await;
    let home_key = cache_key("/");

    let drifted = [
        // Unknown variant tag.
        serde_json::json!({ "Grid": [] }),
        // Galley row with a stray field (rejected by deny_unknown_fields on CachedHomePost).
        serde_json::json!({ "Galley": [{
            "title": "x", "url": "/x", "excerpt": "", "published_at": null,
            "author_id": null, "extra": 1
        }]}),
        // Static wrapping a legacy CachedPage (baked `author` name, no `author_id`).
        serde_json::json!({ "Static": {
            "title": "x", "excerpt": "", "published_at": null, "author": "Legacy Baked Name",
            "featured_image": null, "is_post": false, "seo": null, "body": "OLD CACHED BODY"
        }}),
    ];

    for bad in drifted {
        // Sanity: the drifted shape must NOT deserialize as the current CachedFront.
        assert!(
            serde_json::from_value::<crate::content::CachedFront>(bad.clone()).is_err(),
            "drifted shape must be rejected: {bad}"
        );
        blobs
            .put(&home_key, serde_json::to_vec(&bad).unwrap())
            .await
            .expect("seed a drifted home entry");

        // Serve: the drifted entry is treated as a miss → re-rendered live.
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
                    h.contains("Latest from the galley"),
                    "self-healed live: {h}"
                );
                assert!(
                    !h.contains("OLD CACHED BODY"),
                    "the drifted body is not served: {h}"
                );
            }
            other => panic!("expected Found (self-heal), got {other:?}"),
        }
        // The cache now holds a valid current-format CachedFront.
        let _: crate::content::CachedFront =
            serde_json::from_slice(&blobs.get(&home_key).await.unwrap())
                .expect("the home cache self-healed to a valid CachedFront");
    }
}

/// The refactor's central invariant: the cached (`serve_front`) and uncached
/// (`resolve_path`/`front_page`) front pages are byte-for-byte identical, and the cache-hit
/// (envelope round-trip) render equals the cache-miss (in-memory) render. Uses a post with a
/// non-empty excerpt + a real published_at + a byline so every `CachedHomePost` field is
/// exercised — a dropped field on the round-trip would diverge the HIT from the MISS.
#[tokio::test]
async fn cached_and_uncached_front_page_are_byte_for_byte_identical() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, blobs, theme) = boot(tmp.path());

    let user_id = seed_user(&store, "user-ada", "Ada Lovelace").await;
    // A post exercising all CachedHomePost fields.
    let mut fields: HashMap<String, Value> = HashMap::new();
    fields.insert("slug".to_owned(), Value::String("rich".to_owned()));
    fields.insert(
        "status".to_owned(),
        Value::String(Status::Published.as_str().to_owned()),
    );
    fields.insert("title".to_owned(), Value::String("Rich Post".to_owned()));
    fields.insert(
        "excerpt".to_owned(),
        Value::String("A meaningful excerpt.".to_owned()),
    );
    fields.insert(
        "published_at".to_owned(),
        Value::DateTime(1_700_000_000_000),
    );
    fields.insert(
        "block_tree".to_owned(),
        Value::Json(paragraph_block_tree_json()),
    );
    let post_id = store
        .create(&TypeName::from(POST_TYPE), fields)
        .await
        .unwrap();
    link_author(&store, post_id, user_id).await;

    let settings = SiteSettings::defaults();
    let dir = crate::authors::load_author_directory(&store).await.unwrap();

    let uncached = match content::resolve_path(
        &store,
        &theme,
        &NoCustomBlocks,
        &Chrome {
            now: 0,
            settings: &settings,
            authors: &dir,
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
        other => panic!("expected Found (uncached), got {other:?}"),
    };
    let miss = match serve_path(
        &store,
        &PrerenderCache::new(Arc::clone(&blobs)).begin_render(),
        &theme,
        &NoCustomBlocks,
        &Chrome {
            now: 0,
            settings: &settings,
            authors: &dir,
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
        other => panic!("expected Found (cache miss), got {other:?}"),
    };
    let hit = match serve_path(
        &store,
        &PrerenderCache::new(Arc::clone(&blobs)).begin_render(),
        &theme,
        &NoCustomBlocks,
        &Chrome {
            now: 0,
            settings: &settings,
            authors: &dir,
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
        other => panic!("expected Found (cache hit), got {other:?}"),
    };

    // Sanity: the exercised fields actually appear (so parity is not vacuously over blanks).
    assert!(
        hit.contains("A meaningful excerpt."),
        "excerpt rendered: {hit}"
    );
    assert!(hit.contains("Ada Lovelace"), "byline rendered: {hit}");

    assert_eq!(
        uncached, miss,
        "the uncached (resolve_path) and cache-miss (serve_front build) front pages must match"
    );
    assert_eq!(
        miss, hit,
        "the cache-hit (envelope round-trip) render must equal the cache-miss render"
    );
}
