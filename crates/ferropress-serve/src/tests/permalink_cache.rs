//! The permalink prerender cache: read-through, hits, regen write-through and plugin evictions.

use super::*;
use crate::{Chrome, WidgetBoard};

/// On a cache MISS, `serve_path` renders the published post AND populates the
/// cache (read-through / write-on-miss): afterwards the cache holds the rendered
/// HTML and it equals the served body.
#[tokio::test]
async fn serve_path_read_through_populates_cache() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, blobs, theme) = boot(tmp.path());
    seed_post(&store, SLUG, Status::Published).await;

    let path = format!("/{SLUG}");
    let key = cache_key(&path);

    // Cache is empty before the first request.
    assert!(
        !blobs.exists(&key).await.unwrap(),
        "cache must be empty before the first serve",
    );

    // MISS -> render-on-demand -> populate.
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
        &path,
    )
    .await
    {
        crate::Resolved::Found(html) => html,
        other => panic!("expected Found on a published post, got {other:?}"),
    };
    assert!(
        served.contains(&format!("<p>{PARAGRAPH_TEXT}</p>")),
        "served body must contain the rendered paragraph; was:\n{served}",
    );

    // The cache holds the ENVELOPE (not the composed page): chrome is applied live
    // at request time, so the cache stores only the per-object body + metadata.
    let cached = blobs
        .get(&key)
        .await
        .expect("cache must be populated after a read-through miss");
    let envelope: crate::content::CachedPage =
        serde_json::from_slice(&cached).expect("cache holds a page envelope, not raw HTML");
    assert!(
        envelope.body.contains(&format!("<p>{PARAGRAPH_TEXT}</p>")),
        "the cached envelope's body must hold the rendered paragraph; was:\n{}",
        envelope.body,
    );
    assert!(
        served.contains(&envelope.body),
        "the served page must embed the cached envelope's body",
    );
}

/// A cache HIT composes chrome around the STORED ENVELOPE — proving the hot path
/// reads the envelope from the cache and does NOT re-render the block body. The
/// sentinel body is deliberately NOT the real render, so its presence in the
/// response can only come from the cached envelope.
#[tokio::test]
async fn serve_path_cache_hit_composes_from_stored_envelope() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, blobs, theme) = boot(tmp.path());
    // Publish a post too, so a cache MISS would have rendered the real body —
    // making the sentinel the only way the assertion passes if we hit the cache.
    let id = seed_post(&store, SLUG, Status::Published).await;

    let path = format!("/{SLUG}");
    let key = cache_key(&path);
    const SENTINEL_BODY: &str = "<p>SENTINEL BODY STRAIGHT FROM THE ENVELOPE</p>";

    // Pre-put a page ENVELOPE whose body is the sentinel.
    let envelope = crate::content::CachedPage {
        id: id.0,
        title: "Cached Title".to_owned(),
        excerpt: String::new(),
        published_at: None,
        author_id: None,
        featured: None,
        is_post: true,
        term_ids: Vec::new(),
        template: None,
        comments_open: true,
        summary: String::new(),
        seo: None,
        body: SENTINEL_BODY.to_owned(),
        body_format: crate::content::BODY_FORMAT,
    };
    blobs
        .put(&key, serde_json::to_vec(&envelope).unwrap())
        .await
        .expect("seeding the cache entry");

    // serve_path must compose from the cached envelope, not re-render the post.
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
        &path,
    )
    .await
    {
        crate::Resolved::Found(html) => {
            assert!(
                html.contains(SENTINEL_BODY),
                "served body must come from the cached envelope:\n{html}",
            );
            assert!(
                !html.contains(PARAGRAPH_TEXT),
                "a cache hit must NOT re-render the real post body",
            );
            assert!(
                html.contains("<!doctype html>"),
                "chrome must be composed live around the cached body",
            );
            assert!(
                html.contains("Cached Title"),
                "the cached envelope's title appears in the composed page",
            );
        }
        other => panic!("expected Found (cache hit), got {other:?}"),
    }
}

/// What one regen step must leave in a post's permalink cell.
#[derive(Debug)]
enum Expect {
    /// The cell holds a render with this title.
    Title(&'static str),
    /// The cell holds nothing, and a reader gets a 404.
    Gone,
}

/// One regen step per change kind and publish state, each over a permalink a reader
/// cached BEFORE the store changed: the step must replace the stale render with the new
/// one, or take the page down. Versions rise like a real feed's.
#[tokio::test]
async fn each_post_change_replaces_or_evicts_the_stale_permalink() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, blobs, theme) = boot(tmp.path());
    let engine = ServeEngine::new(
        Arc::clone(&store),
        Arc::clone(&blobs),
        Arc::new(NoCustomBlocks),
    );
    let path = format!("/{SLUG}");
    let key = cache_key(&path);
    let (store_ref, engine_ref, theme_ref, path_ref) = (&store, &engine, &theme, &path);
    let serve = move || async move {
        serve_path(
            store_ref,
            &engine_ref.prerender_cache().begin_render(),
            theme_ref,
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
            path_ref,
        )
        .await
    };
    let check = |step: &str, expect: Expect, cell: Option<Vec<u8>>| match (expect, cell) {
        (Expect::Title(title), Some(bytes)) => {
            let page: crate::content::CachedPage =
                serde_json::from_slice(&bytes).expect("a page envelope");
            assert_eq!(page.title, title, "{step}");
        }
        (Expect::Gone, None) => {}
        (expect, cell) => panic!("{step}: expected {expect:?}, cell holds {cell:?}"),
    };
    let retitle = |title: &str, status: Status| {
        let mut patch: HashMap<String, Value> = HashMap::new();
        patch.insert("title".to_owned(), Value::String(title.to_owned()));
        patch.insert(
            "status".to_owned(),
            Value::String(status.as_str().to_owned()),
        );
        patch
    };
    let post = TypeName::from(POST_TYPE);

    // Create of a published post: written through before any reader asks.
    let id = seed_post(&store, SLUG, Status::Published).await;
    engine
        .apply_change(&change_of(ChangeKind::Create, POST_TYPE, id.0, 1))
        .await
        .unwrap();
    check(
        "create, published",
        Expect::Title("Hello World"),
        blobs.get(&key).await.ok(),
    );

    // Update of a published post: the cached "Hello World" is replaced.
    store
        .update(&post, id, retitle("Retitled", Status::Published))
        .await
        .unwrap();
    engine
        .apply_change(&change_of(ChangeKind::Update, POST_TYPE, id.0, 2))
        .await
        .unwrap();
    check(
        "update, published",
        Expect::Title("Retitled"),
        blobs.get(&key).await.ok(),
    );
    assert!(matches!(serve().await, crate::Resolved::Found(html) if html.contains("Retitled")));

    // Update to a draft: the cached page is evicted, never served stale.
    store
        .update(&post, id, retitle("Retitled", Status::Draft))
        .await
        .unwrap();
    engine
        .apply_change(&change_of(ChangeKind::Update, POST_TYPE, id.0, 3))
        .await
        .unwrap();
    check("update, draft", Expect::Gone, blobs.get(&key).await.ok());
    assert!(matches!(serve().await, crate::Resolved::NotFound));

    // Republished, then deleted: the Delete (carrying the slug) evicts.
    store
        .update(&post, id, retitle("Back", Status::Published))
        .await
        .unwrap();
    engine
        .apply_change(&change_of(ChangeKind::Update, POST_TYPE, id.0, 4))
        .await
        .unwrap();
    check(
        "republished",
        Expect::Title("Back"),
        blobs.get(&key).await.ok(),
    );
    store.delete(&post, id).await.unwrap();
    let mut delete = change_of(ChangeKind::Delete, POST_TYPE, id.0, 5);
    delete.fields = Some(serde_json::json!({ "slug": SLUG }));
    engine.apply_change(&delete).await.unwrap();
    check("delete", Expect::Gone, blobs.get(&key).await.ok());
    assert!(matches!(serve().await, crate::Resolved::NotFound));

    // Create of a draft at the freed slug: nothing to cache.
    let draft = seed_post(&store, SLUG, Status::Draft).await;
    engine
        .apply_change(&change_of(ChangeKind::Create, POST_TYPE, draft.0, 6))
        .await
        .unwrap();
    check("create, draft", Expect::Gone, blobs.get(&key).await.ok());
    assert!(matches!(serve().await, crate::Resolved::NotFound));
}

/// A feed may deliver a change again (at-least-once). A replayed Delete of an old post must
/// not evict the page a NEWER post now publishes at the same slug.
#[tokio::test]
async fn a_replayed_delete_never_evicts_a_newer_page_at_the_same_slug() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, blobs, _) = boot(tmp.path());
    let engine = ServeEngine::new(
        Arc::clone(&store),
        Arc::clone(&blobs),
        Arc::new(NoCustomBlocks),
    );
    let key = cache_key(&format!("/{SLUG}"));

    let old = seed_post(&store, SLUG, Status::Published).await;
    store.delete(&TypeName::from(POST_TYPE), old).await.unwrap();
    let mut delete = change_of(ChangeKind::Delete, POST_TYPE, old.0, 2);
    delete.fields = Some(serde_json::json!({ "slug": SLUG }));
    engine.apply_change(&delete).await.unwrap();

    let new = seed_titled_post(&store, SLUG, "The New Tenant", Status::Published).await;
    engine
        .apply_change(&change_of(ChangeKind::Create, POST_TYPE, new.0, 3))
        .await
        .unwrap();

    engine
        .apply_change(&delete)
        .await
        .expect("the replay applies");
    let cached: crate::content::CachedPage = serde_json::from_slice(
        &blobs
            .get(&key)
            .await
            .expect("the replayed delete evicted the newer page"),
    )
    .unwrap();
    assert_eq!(cached.title, "The New Tenant");
}

/// A `plugin.{id}.*` config change EVICTS exactly the cached pages whose block tree bakes a
/// `Custom` block owned by that plugin — and leaves pages that don't use it untouched.
#[tokio::test]
async fn plugin_setting_change_evicts_only_pages_using_that_plugin() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, blobs, _) = boot(tmp.path());

    // One post BAKES a callout block; one is plain prose.
    let callout_id = seed_post_with_block_tree(
        &store,
        "callout-post",
        Status::Published,
        custom_block_tree_json("callout"),
    )
    .await;
    let plain_id = seed_post(&store, "plain-post", Status::Published).await;
    // A third post bakes a DIFFERENT plugin's block — it must survive a plugin.callout change.
    // This pins the discrimination that the `!referenced_plugin_ids().contains(id)` guard makes:
    // a bug like `!...is_empty()` would still evict this page (its plugin set is non-empty) and
    // pass every other assertion here.
    let gallery_id = seed_post_with_block_tree(
        &store,
        "gallery-post",
        Status::Published,
        custom_block_tree_json("gallery"),
    )
    .await;

    // A galley front (default settings → front_page_id = None) so the conservative `/`
    // eviction does NOT fire and we can assert precisely on the permalink blobs.
    let engine = ServeEngine::new(
        Arc::clone(&store),
        Arc::clone(&blobs),
        Arc::new(NoCustomBlocks),
    )
    .with_settings(SettingsHandle::new(SiteSettings::defaults()));

    let callout_key = cache_key("/callout-post");
    let plain_key = cache_key("/plain-post");
    let gallery_key = cache_key("/gallery-post");

    // Warm all three caches with a normal content write-through.
    for id in [callout_id, plain_id, gallery_id] {
        engine
            .apply_change(&change(ChangeKind::Update, id))
            .await
            .expect("warm cache");
    }
    assert!(
        blobs.exists(&callout_key).await.unwrap(),
        "callout post cached"
    );
    assert!(blobs.exists(&plain_key).await.unwrap(), "plain post cached");
    assert!(
        blobs.exists(&gallery_key).await.unwrap(),
        "gallery post cached"
    );

    // The callout plugin's config changes.
    engine
        .apply_change(&setting_change_with_key(
            ChangeKind::Update,
            "plugin.callout.default_variant",
        ))
        .await
        .expect("plugin-setting change applies");

    assert!(
        !blobs.exists(&callout_key).await.unwrap(),
        "a plugin.callout.* change must EVICT the page baking a callout block",
    );
    assert!(
        blobs.exists(&plain_key).await.unwrap(),
        "a page using NO plugin must SURVIVE the plugin-config change",
    );
    assert!(
        blobs.exists(&gallery_key).await.unwrap(),
        "a page baking a DIFFERENT plugin's block must SURVIVE a plugin.callout change",
    );
}

/// A core (non-plugin) `Setting` change must regenerate NO content pages — the plugin
/// branch is gated on the key parsing to a valid plugin id, preserving the "a settings
/// change regenerates no pages" guardrail for `site.*` / `reading.*` (non-front) keys.
#[tokio::test]
async fn non_plugin_setting_change_evicts_no_content_pages() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, blobs, _) = boot(tmp.path());
    let id = seed_post_with_block_tree(
        &store,
        "callout-post",
        Status::Published,
        custom_block_tree_json("callout"),
    )
    .await;
    let engine = ServeEngine::new(
        Arc::clone(&store),
        Arc::clone(&blobs),
        Arc::new(NoCustomBlocks),
    )
    .with_settings(SettingsHandle::new(SiteSettings::defaults()));
    let key = cache_key("/callout-post");
    engine
        .apply_change(&change(ChangeKind::Update, id))
        .await
        .expect("warm cache");
    assert!(blobs.exists(&key).await.unwrap(), "cached");

    engine
        .apply_change(&setting_change_with_key(ChangeKind::Update, "site.title"))
        .await
        .expect("core setting change applies");

    assert!(
        blobs.exists(&key).await.unwrap(),
        "a core (non-plugin) setting change must not evict content pages",
    );
}

/// The eviction fires on a plugin-config DELETE too, not only Create/Update: clearing a
/// plugin's config reverts `fp_get_setting` to the plugin's compiled-in default, an equally
/// stale change. (The `SETTING_TYPE` branch is deliberately kind-agnostic.)
#[tokio::test]
async fn plugin_setting_delete_change_also_evicts() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, blobs, _) = boot(tmp.path());
    let id = seed_post_with_block_tree(
        &store,
        "callout-post",
        Status::Published,
        custom_block_tree_json("callout"),
    )
    .await;
    let engine = ServeEngine::new(
        Arc::clone(&store),
        Arc::clone(&blobs),
        Arc::new(NoCustomBlocks),
    )
    .with_settings(SettingsHandle::new(SiteSettings::defaults()));
    let key = cache_key("/callout-post");
    engine
        .apply_change(&change(ChangeKind::Update, id))
        .await
        .expect("warm cache");
    assert!(blobs.exists(&key).await.unwrap(), "cached");

    engine
        .apply_change(&setting_change_with_key(
            ChangeKind::Delete,
            "plugin.callout.default_variant",
        ))
        .await
        .expect("plugin-setting delete applies");

    assert!(
        !blobs.exists(&key).await.unwrap(),
        "a plugin-config DELETE must also evict pages baking that plugin's blocks",
    );
}

/// A static front page that bakes the plugin's block: a plugin-config change must evict BOTH
/// the page's own permalink blob AND the `/` LISTING blob (a `CachedFront::Static` bakes the
/// page body under a different key than its permalink).
#[tokio::test]
async fn plugin_setting_change_evicts_the_static_front_listing_blob() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, blobs, _) = boot(tmp.path());

    // A published static front page that bakes a callout block.
    let page_id = seed_page_with_block_tree(
        &store,
        "home",
        Status::Published,
        custom_block_tree_json("callout"),
    )
    .await;
    seed_setting(&store, "reading.show_on_front", "\"page\"").await;
    seed_setting(&store, "reading.page_on_front", &page_id.0.to_string()).await;
    let settings = crate::settings::load_site_settings(&store).await.unwrap();
    assert_eq!(
        settings.front_page_id,
        Some(page_id.0),
        "front page configured"
    );

    let engine = ServeEngine::new(
        Arc::clone(&store),
        Arc::clone(&blobs),
        Arc::new(NoCustomBlocks),
    )
    .with_settings(SettingsHandle::new(settings));

    // Simulate both the `/` listing blob and the page's own permalink being cached.
    let front_key = cache_key("/");
    let page_key = cache_key("/home");
    blobs
        .put(&front_key, b"cached-front".to_vec())
        .await
        .unwrap();
    blobs.put(&page_key, b"cached-page".to_vec()).await.unwrap();

    engine
        .apply_change(&setting_change_with_key(
            ChangeKind::Update,
            "plugin.callout.default_variant",
        ))
        .await
        .expect("plugin-setting change applies");

    assert!(
        !blobs.exists(&front_key).await.unwrap(),
        "the static-front `/` LISTING blob must be evicted when the front page bakes the plugin",
    );
    assert!(
        !blobs.exists(&page_key).await.unwrap(),
        "the front page's own permalink blob must be evicted",
    );
}

/// Without a settings handle the engine cannot identify the static front page, so it evicts
/// `/` CONSERVATIVELY on a plugin-config change — parity with `invalidate_front_for_content`'s
/// None branch (the read path caches `/` regardless of whether this engine holds a handle).
#[tokio::test]
async fn plugin_setting_change_without_settings_handle_evicts_front_conservatively() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, blobs, _) = boot(tmp.path());
    seed_post_with_block_tree(
        &store,
        "callout-post",
        Status::Published,
        custom_block_tree_json("callout"),
    )
    .await;
    // No `.with_settings(...)`.
    let engine = ServeEngine::new(
        Arc::clone(&store),
        Arc::clone(&blobs),
        Arc::new(NoCustomBlocks),
    );

    let front_key = cache_key("/");
    blobs
        .put(&front_key, b"cached-front".to_vec())
        .await
        .unwrap();

    engine
        .apply_change(&setting_change_with_key(
            ChangeKind::Update,
            "plugin.callout.default_variant",
        ))
        .await
        .expect("plugin-setting change applies");

    assert!(
        !blobs.exists(&front_key).await.unwrap(),
        "without a settings handle, `/` must be evicted conservatively on a plugin-config change",
    );
}

/// A nested Page (multi-segment materialized `path`) is evicted by its FULL path — the
/// headline case for the `/parent/child` hierarchy. Its cache key derives from `path` (not
/// `slug`), so eviction must key on `prerender/permalink/docs/guide.html`.
#[tokio::test]
async fn plugin_setting_change_evicts_a_nested_page_by_its_full_path() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, blobs, _) = boot(tmp.path());

    seed_page_with_block_tree(
        &store,
        "docs/guide",
        Status::Published,
        custom_block_tree_json("callout"),
    )
    .await;
    // Default settings (galley front) so the conservative `/` eviction does not fire.
    let engine = ServeEngine::new(
        Arc::clone(&store),
        Arc::clone(&blobs),
        Arc::new(NoCustomBlocks),
    )
    .with_settings(SettingsHandle::new(SiteSettings::defaults()));

    let nested_key = cache_key("/docs/guide");
    assert_eq!(
        nested_key.0, "prerender/permalink/docs/guide.html",
        "a nested page keys on its full materialized path"
    );
    blobs
        .put(&nested_key, b"cached-nested".to_vec())
        .await
        .unwrap();

    engine
        .apply_change(&setting_change_with_key(
            ChangeKind::Update,
            "plugin.callout.default_variant",
        ))
        .await
        .expect("plugin-setting change applies");

    assert!(
        !blobs.exists(&nested_key).await.unwrap(),
        "a nested page baking the plugin must be evicted by its full /parent/child path",
    );
}

/// A row whose block tree fails to PARSE must be logged-and-skipped, NEVER abort the scan —
/// else one bad row would silently leave the rest of the plugin's pages stale (a partial miss
/// worse than the pre-fix status quo). The corrupt row is seeded FIRST (lower id → scanned
/// first), so a regression that `?`-propagated the parse error would abort before reaching the
/// healthy callout page and this test would catch it.
#[tokio::test]
async fn a_malformed_block_tree_row_does_not_abort_the_plugin_eviction_scan() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, blobs, _) = boot(tmp.path());

    // Valid JSON that does NOT deserialize into a BlockTree (`schema_version` must be a u32),
    // so `BlockTree::from_json_value` returns Err on it during the eviction scan.
    seed_post_with_block_tree(
        &store,
        "corrupt-post",
        Status::Published,
        serde_json::json!({ "schema_version": "not-a-number", "blocks": [] }),
    )
    .await;
    // A healthy callout page AFTER it (higher id → scanned later).
    let good_id = seed_post_with_block_tree(
        &store,
        "good-callout",
        Status::Published,
        custom_block_tree_json("callout"),
    )
    .await;

    let engine = ServeEngine::new(
        Arc::clone(&store),
        Arc::clone(&blobs),
        Arc::new(NoCustomBlocks),
    )
    .with_settings(SettingsHandle::new(SiteSettings::defaults()));

    let good_key = cache_key("/good-callout");
    engine
        .apply_change(&change(ChangeKind::Update, good_id))
        .await
        .expect("warm good cache");
    assert!(blobs.exists(&good_key).await.unwrap(), "good post cached");

    engine
        .apply_change(&setting_change_with_key(
            ChangeKind::Update,
            "plugin.callout.default_variant",
        ))
        .await
        .expect("the plugin change must apply despite a corrupt row");

    assert!(
        !blobs.exists(&good_key).await.unwrap(),
        "the corrupt row must be skipped (not abort the scan) so the healthy callout page is still evicted",
    );
}
