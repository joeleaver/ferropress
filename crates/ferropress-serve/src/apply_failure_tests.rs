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
    let (gap, store, blobs, _settings, taxonomies, _title, tags) = boot_with_gap(dir.path()).await;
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
        !blobs.exists(&cache_key("/hello")).await.expect("exists"),
        "the rebuild drops every cached page: any of them may bake the stale term"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_failed_reload_holds_the_cache_clock_back() {
    let dir = tempfile::tempdir().expect("tempdir");
    let gap = GapStore::open(dir.path());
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
        engine.prerender_cache().begin_render().tag() < Some(commit_version(1_000)),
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
    let store: Arc<dyn RhypeStore> = GapStore::open(dir.path());
    let flaky = FlakyBlobs::new(dir.path());
    let blobs: Arc<dyn BlobStore> = flaky.clone();
    let engine = engine_over(&store, &blobs);

    flaky.failing_writes.store(1, Ordering::SeqCst);
    assert!(
        engine.apply_change(&post_delete(7, "gone")).await.is_err(),
        "a failed eviction fails the change"
    );
    assert!(
        engine.prerender_cache().begin_render().tag() < Some(commit_version(7)),
        "renders must not claim a change whose eviction failed"
    );
}

/// The loop answers a failed cache step by rebuilding: a stale cell that the failed
/// eviction left behind is dropped with the rest of the cache.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_failed_cache_eviction_in_the_loop_drops_the_whole_cache() {
    let dir = tempfile::tempdir().expect("tempdir");
    let store: Arc<dyn RhypeStore> = GapStore::open(dir.path());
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
    engine_over(&store, &blobs)
        .run_regen(RegenFeed {
            stream: Box::pin(UnboundedReceiverStream::new(rx)),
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

fn change_of(version: u64, type_name: &str) -> Change {
    Change {
        version,
        kind: ChangeKind::Create,
        type_name: TypeName::from(type_name),
        object_id: ObjectId(1),
        fields: None,
        origin: None,
    }
}

/// A `Redirect` change whose table reload fails must fail the change: logging and moving
/// on would leave a rename's 301 unknown to this instance until some unrelated redirect
/// change. The clock stays put, and the retried change loads the new redirect.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_failed_redirect_reload_fails_the_change() {
    use crate::redirects::{RedirectHandle, RedirectMap};
    let dir = tempfile::tempdir().expect("tempdir");
    let gap = GapStore::open(dir.path());
    let store: Arc<dyn RhypeStore> = gap.clone();
    let blobs: Arc<dyn BlobStore> = Arc::new(LocalFsBlobStore::new(dir.path().join("blobs")));
    let redirects = RedirectHandle::new(RedirectMap::default());
    let engine = engine_over(&store, &blobs).with_redirects(redirects.clone());
    create(
        &store,
        ferropress_core::REDIRECT_TYPE,
        &[
            ("from_path", s("/old")),
            ("to_path", s("/new")),
            ("status_code", Value::U32(301)),
        ],
    )
    .await;

    gap.failing_scans.store(1, Ordering::SeqCst);
    let change = change_of(40, ferropress_core::REDIRECT_TYPE);
    assert!(
        engine.apply_change(&change).await.is_err(),
        "a failed redirect reload fails the change"
    );
    assert!(redirects.lookup("/old").is_none());
    assert!(
        engine.prerender_cache().begin_render().tag() < Some(commit_version(40)),
        "renders must not claim a change whose reload failed"
    );

    engine
        .apply_change(&change)
        .await
        .expect("the retry applies");
    assert_eq!(
        redirects.lookup("/old").map(|t| t.to),
        Some("/new".to_owned())
    );
    assert_eq!(
        engine.prerender_cache().begin_render().tag(),
        Some(commit_version(40))
    );
}

/// The menu twin of [`a_failed_redirect_reload_fails_the_change`]: a failed menu reload
/// fails the change and holds the clock back, so the loop rebuilds rather than keep framing
/// every page with the old nav.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_failed_menu_reload_fails_the_change() {
    use crate::menus::load_tests::{ItemSeed, bind_location, seed_item, seed_menu};
    use crate::menus::{MenuHandle, MenuSet};
    let dir = tempfile::tempdir().expect("tempdir");
    let gap = GapStore::open(dir.path());
    let store: Arc<dyn RhypeStore> = gap.clone();
    let blobs: Arc<dyn BlobStore> = Arc::new(LocalFsBlobStore::new(dir.path().join("blobs")));
    let menus = MenuHandle::new(MenuSet::default());
    let engine = engine_over(&store, &blobs).with_menus(menus.clone());
    let menu = seed_menu(&store, "main").await;
    bind_location(&store, "primary", menu).await;
    let home = ferropress_core::LinkTarget::Custom {
        url: "/".to_owned(),
    };
    seed_item(&store, menu, ItemSeed::new("Home", 0, home)).await;

    gap.failing_scans.store(1, Ordering::SeqCst);
    let change = change_of(41, ferropress_core::MENU_ITEM_TYPE);
    assert!(engine.apply_change(&change).await.is_err());
    assert!(menus.current().is_empty(), "the handle kept its old set");
    assert!(engine.prerender_cache().begin_render().tag() < Some(commit_version(41)));

    engine
        .apply_change(&change)
        .await
        .expect("the retry applies");
    let primary = menus.current();
    let primary = primary.location("primary").expect("primary is bound");
    assert_eq!(primary.len(), 1);
    assert_eq!(primary[0].label, "Home");
}
