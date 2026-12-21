//! A change the regen loop cannot fully apply takes the gap path.
//!
//! A live handle that fails to reload, or a cache cell that fails to be rewritten or
//! evicted, leaves state behind the change with no later event owed to fix it. So
//! `apply_change` must not advance the cache clock past it, and the loop must rebuild
//! every piece of derived state, as it does for a feed gap.

use super::*;
use crate::cache::commit_version;

fn term_change(version: u64, term: ObjectId) -> Change {
    Change {
        version,
        kind: ChangeKind::Update,
        type_name: TypeName::from(TERM_TYPE),
        object_id: term,
        fields: None,
        origin: None,
    }
}

/// The tag a render starting now carries. A render that carries none (the loop is dead)
/// writes nothing, so it would pass any `< Some(..)` comparison vacuously: insist on one.
fn live_tag(engine: &ServeEngine) -> CellVersion {
    engine
        .prerender_cache()
        .begin_render()
        .tag()
        .expect("a live cache clock tags its renders")
}

fn post_delete(version: u64, slug: &str) -> Change {
    Change {
        version,
        kind: ChangeKind::Delete,
        type_name: TypeName::from(POST_TYPE),
        object_id: ObjectId(1),
        fields: Some(serde_json::json!({ "slug": slug })),
        origin: None,
    }
}

/// The reviewer's scenario: a term change whose taxonomy reload fails transiently.
/// Logging and moving on would leave the term's old name (or, for a new term, no term
/// at all) in the live set until some later term change, and every page rendered
/// meanwhile, regen renders included, would bake it. The loop must rebuild instead.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_failed_taxonomy_reload_rebuilds_all_derived_state() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (gap, store, blobs, _settings, taxonomies, _title, tags, _search) =
        boot_with_gap(dir.path()).await;
    let term = seed_term(&store, tags, "rust").await;
    // The term's taxonomy link is eventless, so touch the term once it is linked: the
    // reload that touch triggers sees the term in its taxonomy.
    let rename = async |name: &str| {
        let mut patch: HashMap<String, Value> = HashMap::new();
        patch.insert("name".to_owned(), s(name));
        store
            .update(&TypeName::from(TERM_TYPE), term, patch)
            .await
            .expect("rename the term");
    };
    rename("Rust").await;
    eventually("the term reached the live set", async || {
        taxonomies.current().term(term.0).is_some()
    })
    .await;

    // Let the loop finish the changes above first: a reload of theirs still running when the
    // rename lands could read it, and the live set would show it with no reload failed. The
    // feed is in order, so a post cached now means they are all applied.
    seed_post(&store, "settled").await;
    eventually("the loop caught up", async || {
        blobs.exists(&cache_key("/settled")).await.expect("exists")
    })
    .await;

    // The reload this rename triggers fails once.
    gap.failing_scans.store(1, Ordering::SeqCst);
    rename("Renamed").await;

    eventually(
        "the rename reached the live set despite the failed reload",
        async || {
            taxonomies
                .current()
                .term(term.0)
                .is_some_and(|t| t.name == "Renamed")
        },
    )
    .await;
    assert_eq!(
        gap.failing_scans.load(Ordering::SeqCst),
        0,
        "the injected failure was consumed"
    );
    assert!(
        !blobs.exists(&cache_key("/settled")).await.expect("exists"),
        "the rebuild drops every cached page: any of them may bake the stale term"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_failed_reload_holds_the_cache_clock_back() {
    let dir = tempfile::tempdir().expect("tempdir");
    let gap = GapStore::open();
    let store: Arc<dyn RhypeStore> = gap.clone();
    let blobs: Arc<dyn BlobStore> = Arc::new(LocalFsBlobStore::new(dir.path().join("blobs")));
    let taxonomies = TaxonomyHandle::new(load_taxonomies(&store).await.expect("taxonomies"));
    let engine = engine_over(&store, &blobs).with_taxonomies(taxonomies);

    gap.failing_scans.store(1, Ordering::SeqCst);
    assert!(
        engine
            .apply_change(&term_change(1_000, ObjectId(1)))
            .await
            .is_err(),
        "a failed reload fails the change"
    );
    assert!(
        live_tag(&engine) < commit_version(1_000),
        "renders must not claim a change whose reload failed"
    );

    engine
        .apply_change(&term_change(1_000, ObjectId(1)))
        .await
        .expect("the retried change applies");
    assert_eq!(
        engine.prerender_cache().begin_render().tag(),
        Some(commit_version(1_000))
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_failed_cache_eviction_holds_the_cache_clock_back() {
    let dir = tempfile::tempdir().expect("tempdir");
    let store: Arc<dyn RhypeStore> = GapStore::open();
    let flaky = FlakyBlobs::new(dir.path());
    let blobs: Arc<dyn BlobStore> = flaky.clone();
    let engine = engine_over(&store, &blobs);

    flaky.failing_writes.store(1, Ordering::SeqCst);
    assert!(
        engine.apply_change(&post_delete(7, "gone")).await.is_err(),
        "a failed eviction fails the change"
    );
    assert!(
        live_tag(&engine) < commit_version(7),
        "renders must not claim a change whose eviction failed"
    );
}

/// The loop answers a failed cache step by rebuilding: a stale cell that the failed
/// eviction left behind is dropped with the rest of the cache.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_failed_cache_eviction_in_the_loop_drops_the_whole_cache() {
    let dir = tempfile::tempdir().expect("tempdir");
    let store: Arc<dyn RhypeStore> = GapStore::open();
    let flaky = FlakyBlobs::new(dir.path());
    let blobs: Arc<dyn BlobStore> = flaky.clone();
    blobs
        .put(&cache_key("/gone"), b"the deleted post".to_vec())
        .await
        .expect("seed a cached page");

    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    tx.send(FeedEvent::Change(post_delete(7, "gone")))
        .expect("queue the change");
    drop(tx);
    // Every one of the change's evictions fails; the rebuild's own drop does not.
    flaky.failing_writes.store(usize::MAX, Ordering::SeqCst);
    let engine = engine_over(&store, &blobs);
    engine
        .run_regen(RegenFeed {
            stream: Box::pin(UnboundedReceiverStream::new(rx)),
            redirects: None,
            media_aliases: None,
            site_files: None,
            running: engine.prerender_cache().regen_running(),
        })
        .await
        .expect("the regen loop");

    assert_eq!(
        flaky.cache_drops.load(Ordering::SeqCst),
        1,
        "the failed change was answered with one rebuild"
    );
    assert!(
        !blobs.exists(&cache_key("/gone")).await.expect("exists"),
        "the deleted post's page must not stay cached"
    );
}

/// A plugin config change whose page scan fails is still fully applied: with no scan to say
/// which pages bake the plugin, every page cached before the change is evicted at its
/// commit. No whole-state rebuild follows, so a peer's page cached at or after the commit
/// stays, and a store that keeps failing that scan cannot stall the loop through it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_failed_plugin_page_scan_evicts_every_older_page_at_the_commit() {
    let dir = tempfile::tempdir().expect("tempdir");
    let gap = GapStore::open();
    let store: Arc<dyn RhypeStore> = gap.clone();
    let flaky = FlakyBlobs::new(dir.path());
    let blobs: Arc<dyn BlobStore> = flaky.clone();
    let engine = engine_over(&store, &blobs);
    for (path, commit) in [("/baked", 4), ("/peer", 9)] {
        let written = blobs
            .put_versioned(
                &cache_key(path),
                commit_version(commit),
                CellWrite::Bytes(path.as_bytes().to_vec()),
            )
            .await
            .expect("seed a cached page");
        assert!(written);
    }

    gap.failing_scans.store(1, Ordering::SeqCst);
    let change = Change {
        version: 9,
        kind: ChangeKind::Update,
        type_name: TypeName::from(SETTING_TYPE),
        object_id: ObjectId(1),
        fields: Some(serde_json::json!({ "key": "plugin.callout.variant" })),
        origin: None,
    };
    engine
        .apply_change(&change)
        .await
        .expect("a failed scan does not fail the change");

    assert_eq!(
        gap.failing_scans.load(Ordering::SeqCst),
        0,
        "the scan failed"
    );
    assert_eq!(
        live_tag(&engine),
        commit_version(9),
        "the change is applied"
    );
    assert!(
        !blobs.exists(&cache_key("/baked")).await.expect("exists"),
        "a page cached before the change may bake the old config"
    );
    assert!(
        blobs.exists(&cache_key("/peer")).await.expect("exists"),
        "a page cached at the change's commit already saw it"
    );
    assert_eq!(
        flaky.cache_drops.load(Ordering::SeqCst),
        0,
        "no whole-cache rebuild"
    );
}
