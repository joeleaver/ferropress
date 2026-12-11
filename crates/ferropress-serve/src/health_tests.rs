//! The regen loop reports its health: a retried step that keeps failing stalls it, an
//! ended loop fails it, and neither serves a cached entry that may be stale.

use super::*;
use crate::RegenHealth;
use crate::health::{ESCALATE_AFTER, Stalls};
use crate::resync::retry_until_ok;

/// A step is escalated only once it has failed [`ESCALATE_AFTER`] times in a row, and stays
/// stalled until it succeeds.
#[tokio::test]
async fn a_step_that_keeps_failing_is_stalled_until_it_succeeds() {
    let stalls = Stalls::default();
    let fail_first = ESCALATE_AFTER as usize + 2;
    let mut seen = Vec::new();
    let value = retry_until_ok(FAST_BACKOFF, &stalls, "the test step", || {
        let attempt = seen.len();
        seen.push(stalls.any());
        async move {
            if attempt < fail_first {
                Err(CoreError::Store("injected".to_owned()))
            } else {
                Ok(attempt)
            }
        }
    })
    .await;

    assert_eq!(value, fail_first);
    let escalated_from = ESCALATE_AFTER as usize;
    assert!(
        seen[..escalated_from].iter().all(|stalled| !stalled),
        "no stall before {ESCALATE_AFTER} failures in a row: {seen:?}"
    );
    assert!(
        seen[escalated_from..].iter().all(|stalled| *stalled),
        "stalled from then until it succeeds: {seen:?}"
    );
    assert!(!stalls.any(), "the success clears the stall");
}

/// A rebuild whose cache drop keeps failing reports the loop stalled, and serves no cached
/// entry meanwhile: the drop it cannot make is what would have hidden the stale ones.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stalled_rebuild_fails_health_and_serves_nothing_cached() {
    let dir = tempfile::tempdir().expect("tempdir");
    let store: Arc<dyn RhypeStore> = GapStore::open();
    let flaky = FlakyBlobs::new(dir.path());
    let blobs: Arc<dyn BlobStore> = flaky.clone();
    let page = cache_key("/hello");
    blobs
        .put(&page, b"stale".to_vec())
        .await
        .expect("seed a cached page");
    let engine = Arc::new(engine_over(&store, &blobs));
    let cache = engine.prerender_cache();
    assert_eq!(
        cache.begin_render().get(&page).await.expect("served"),
        b"stale"
    );

    flaky.failing_drops.store(usize::MAX, Ordering::SeqCst);
    let rebuild = tokio::spawn({
        let engine = Arc::clone(&engine);
        async move { engine.resync_all("test gap").await }
    });
    eventually("the rebuild is reported stalled", async || {
        cache.health() == RegenHealth::Stalled
    })
    .await;
    assert!(
        blobs.exists(&page).await.expect("exists"),
        "the drop has not landed"
    );
    assert!(
        cache.begin_render().get(&page).await.is_err(),
        "a stalled rebuild serves no cached entry"
    );

    flaky.failing_drops.store(0, Ordering::SeqCst);
    rebuild
        .await
        .expect("the rebuild finishes once the drop succeeds");
    assert_eq!(cache.health(), RegenHealth::Healthy);
    assert!(
        cache.begin_render().get(&page).await.is_err(),
        "the stale page was dropped"
    );
}

/// Once the loop ends, its cache is neither read nor filled and the loop reports itself
/// ended: nothing would evict an entry that goes stale from then on.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_ended_loop_fails_health_and_serves_nothing_cached() {
    let dir = tempfile::tempdir().expect("tempdir");
    let store: Arc<dyn RhypeStore> = GapStore::open();
    let blobs: Arc<dyn BlobStore> = Arc::new(LocalFsBlobStore::new(dir.path().join("blobs")));
    let engine = engine_over(&store, &blobs);
    let cache = engine.prerender_cache();
    let page = cache_key("/hello");
    let feed = engine.start_regen().await.expect("start regen");
    assert!(
        cache
            .begin_render()
            .fill(&page, b"cached".to_vec())
            .await
            .expect("fill"),
        "a running loop's renders are cached"
    );
    assert_eq!(cache.health(), RegenHealth::Healthy);

    let (tx, rx) = tokio::sync::mpsc::unbounded_channel::<FeedEvent>();
    drop(tx);
    engine
        .run_regen(RegenFeed {
            stream: Box::pin(UnboundedReceiverStream::new(rx)),
            redirects: None,
            media_aliases: None,
            ..feed
        })
        .await
        .expect("the loop returns when its feed ends");

    assert_eq!(cache.health(), RegenHealth::Ended);
    assert!(blobs.exists(&page).await.expect("exists"));
    assert!(
        cache.begin_render().get(&page).await.is_err(),
        "an ended loop's cache is not served"
    );
}

/// A feed dropped before any loop ran it (say, its task was aborted before its first poll)
/// keeps nothing current either: health fails and nothing cached is served.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_feed_dropped_before_its_loop_ran_fails_health() {
    let dir = tempfile::tempdir().expect("tempdir");
    let store: Arc<dyn RhypeStore> = GapStore::open();
    let blobs: Arc<dyn BlobStore> = Arc::new(LocalFsBlobStore::new(dir.path()));
    let engine = engine_over(&store, &blobs);
    let feed = engine.start_regen().await.expect("start regen");
    assert_eq!(engine.prerender_cache().health(), RegenHealth::Healthy);

    drop(feed);

    assert_eq!(engine.prerender_cache().health(), RegenHealth::Ended);
    assert!(engine.prerender_cache().begin_render().tag().is_none());
}
