//! The live regen loop driven off a real change feed.

use super::*;

/// The LIVE regeneration loop — `subscribe` -> `StreamExt::next` -> `apply_change`,
/// exactly as `ferropress-server` spawns it — regenerates a page's cache entry
/// after a real content change. This covers the subscription wiring that the
/// per-change-handler tests above do not exercise.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn live_regen_loop_regenerates_on_change() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, blobs, _) = boot(tmp.path());
    let id = seed_post(&store, SLUG, Status::Published).await;

    let path = format!("/{SLUG}");
    let key = cache_key(&path);
    assert!(!blobs.exists(&key).await.unwrap(), "cache starts empty");

    // Spawn the real loop. It subscribes to the change feed and runs for the
    // task's lifetime — the same shape `ferropress-server` boots.
    let engine = Arc::new(ServeEngine::new(
        Arc::clone(&store),
        Arc::clone(&blobs),
        Arc::new(NoCustomBlocks),
    ));
    let regen = Arc::clone(&engine);
    let handle = tokio::spawn(async move {
        let _ = regen.regen_loop().await;
    });

    // Drive real changes and wait (bounded) for the loop to regenerate the page.
    // Each iteration makes a genuine field change (so the engine always publishes
    // a change) and re-touches, so that even if the first update races the loop's
    // subscription, a later one is delivered post-subscribe.
    let mut regenerated = false;
    for i in 0..200u32 {
        let mut patch: HashMap<String, Value> = HashMap::new();
        patch.insert("title".to_owned(), Value::String(format!("touch {i}")));
        store
            .update(&TypeName::from(POST_TYPE), id, patch)
            .await
            .expect("touch update");
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        if blobs.exists(&key).await.unwrap() {
            regenerated = true;
            break;
        }
    }
    handle.abort();

    assert!(
        regenerated,
        "the live regen loop must regenerate the page's cache entry after a change",
    );
    let cached = blobs.get(&key).await.expect("cache populated");
    let envelope: crate::content::CachedPage =
        serde_json::from_slice(&cached).expect("regenerated cache entry is a page envelope");
    assert!(
        envelope.body.contains(&format!("<p>{PARAGRAPH_TEXT}</p>")),
        "regenerated envelope must hold the rendered body; was:\n{}",
        envelope.body,
    );
}

/// A Delete change carrying the deleted object's slug (the engine now publishes it)
/// EVICTS the cached page — the per-change-handler proof of delete-eviction.
#[tokio::test]
async fn regen_evicts_cache_on_delete() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, blobs, _) = boot(tmp.path());
    let id = seed_post(&store, SLUG, Status::Published).await;

    let engine = ServeEngine::new(
        Arc::clone(&store),
        Arc::clone(&blobs),
        Arc::new(NoCustomBlocks),
    );
    let key = cache_key(&format!("/{SLUG}"));

    // Populate the cache (write-through), then confirm it's present.
    engine
        .apply_change(&change(ChangeKind::Update, id))
        .await
        .expect("write-through");
    assert!(blobs.exists(&key).await.unwrap(), "cache populated");

    // A delete carrying the slug evicts it.
    let del = Change {
        version: 2,
        kind: ChangeKind::Delete,
        type_name: TypeName::from(POST_TYPE),
        object_id: id,
        fields: Some(serde_json::json!({ "slug": SLUG })),
        origin: None,
    };
    engine.apply_change(&del).await.expect("evict on delete");
    assert!(
        !blobs.exists(&key).await.unwrap(),
        "the deleted page's cache entry must be evicted"
    );
}

/// The PRIMARY Create/Update path reads the slug straight off the change feed (no
/// re-`get`). Proven deterministically: the change references a NON-EXISTENT object
/// id but carries the slug on its `fields`, and a published entity lives at that
/// slug. Reading the slug off the feed renders + caches `/<slug>`; the fallback
/// re-`get` of the missing id would instead error (`NotFound`) and cache nothing —
/// so a written cache entry can ONLY mean the slug came from the feed.
#[tokio::test]
async fn regen_uses_slug_from_change_feed_without_reget() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, blobs, _) = boot(tmp.path());
    // The published entity lives at SLUG (resolved by slug, not by object id).
    seed_post(&store, SLUG, Status::Published).await;

    let engine = ServeEngine::new(
        Arc::clone(&store),
        Arc::clone(&blobs),
        Arc::new(NoCustomBlocks),
    );
    let key = cache_key(&format!("/{SLUG}"));
    assert!(!blobs.exists(&key).await.unwrap(), "cache starts empty");

    // Object id 99_999 does not exist — a fallback re-`get` would error. The slug
    // comes off the feed instead, so the page renders and is cached.
    let change = Change {
        version: 1,
        kind: ChangeKind::Update,
        type_name: TypeName::from(POST_TYPE),
        object_id: ObjectId(99_999),
        fields: Some(serde_json::json!({ "slug": SLUG })),
        origin: None,
    };
    engine
        .apply_change(&change)
        .await
        .expect("apply must succeed via the slug-from-feed path (no re-get)");
    assert!(
        blobs.exists(&key).await.unwrap(),
        "slug read off the feed -> /{SLUG} rendered + cached without a re-get"
    );
}

/// The LIVE proof that consuming the upstream delete-fields fix works end to end:
/// a real `store.delete` makes the engine publish a Delete `ChangeEvent` carrying
/// the deleted object's slug, our adapter forwards it, and the regen loop evicts
/// the cached page — the former persistent-stale gap, now closed.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn live_regen_evicts_on_delete() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, blobs, _) = boot(tmp.path());
    let id = seed_post(&store, SLUG, Status::Published).await;
    let key = cache_key(&format!("/{SLUG}"));

    let engine = Arc::new(ServeEngine::new(
        Arc::clone(&store),
        Arc::clone(&blobs),
        Arc::new(NoCustomBlocks),
    ));
    let regen = Arc::clone(&engine);
    let handle = tokio::spawn(async move {
        let _ = regen.regen_loop().await;
    });

    // 1. Get the page cached (touch-update loop, post-subscribe — same shape as
    //    live_regen_loop_regenerates_on_change, to dodge the subscribe race).
    let mut cached = false;
    for i in 0..200u32 {
        let mut patch: HashMap<String, Value> = HashMap::new();
        patch.insert("title".to_owned(), Value::String(format!("touch {i}")));
        store
            .update(&TypeName::from(POST_TYPE), id, patch)
            .await
            .expect("touch update");
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        if blobs.exists(&key).await.unwrap() {
            cached = true;
            break;
        }
    }
    assert!(cached, "page must be cached before the delete");

    // 2. Delete it; the Delete change carries the slug, so the loop evicts.
    store
        .delete(&TypeName::from(POST_TYPE), id)
        .await
        .expect("delete");
    let mut evicted = false;
    for _ in 0..200u32 {
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        if !blobs.exists(&key).await.unwrap() {
            evicted = true;
            break;
        }
    }
    handle.abort();
    assert!(
        evicted,
        "the live regen loop must evict the deleted page's cache entry"
    );
}

/// Once the regen loop dies, request renders stop filling the cache: nothing is left to
/// apply the next change, so a render cached now could stay stale with no eviction owed.
/// The miss is still rendered and served.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_killed_regen_loop_stops_request_renders_filling_the_cache() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, blobs, theme) = boot(tmp.path());
    let id = seed_post(&store, SLUG, Status::Published).await;
    let engine = Arc::new(ServeEngine::new(
        Arc::clone(&store),
        Arc::clone(&blobs),
        Arc::new(NoCustomBlocks),
    ));
    let regen = Arc::clone(&engine);
    let handle = tokio::spawn(async move {
        let _ = regen.regen_loop().await;
    });
    // Wait until the loop is demonstrably running: it regenerated the post.
    let mut running = false;
    for i in 0..200u32 {
        let mut patch: HashMap<String, Value> = HashMap::new();
        patch.insert("title".to_owned(), Value::String(format!("touch {i}")));
        store
            .update(&TypeName::from(POST_TYPE), id, patch)
            .await
            .expect("touch update");
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        if blobs.exists(&cache_key(&format!("/{SLUG}"))).await.unwrap() {
            running = true;
            break;
        }
    }
    assert!(
        running,
        "the regen loop must be running before it is killed"
    );
    assert!(
        engine.prerender_cache().begin_render().tag().is_some(),
        "a live loop's renders are tagged"
    );

    handle.abort();
    let _ = handle.await;

    // A page the dead loop never saw: a miss.
    seed_post(&store, "after-the-loop", Status::Published).await;
    let path = "/after-the-loop";
    let served = serve_path(
        &store,
        &engine.prerender_cache().begin_render(),
        &theme,
        &NoCustomBlocks,
        &SiteSettings::defaults(),
        &AuthorDirectory::default(),
        &crate::MenuSet::default(),
        &crate::ContentIndex::default(),
        &crate::TaxonomySet::default(),
        path,
    )
    .await;
    assert!(
        matches!(served, crate::Resolved::Found(_)),
        "the miss is still rendered and served; got {served:?}"
    );
    assert!(
        !blobs.exists(&cache_key(path)).await.unwrap(),
        "a render made after the regen loop died must not be cached"
    );
}
