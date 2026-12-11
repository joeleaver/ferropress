//! The remote change feed's heartbeat rows: they flow, they never reach a
//! consumer, and they do not outlive their feeds.
//!
//! Runs only with the `remote` feature (see `remote.rs`).
#![cfg(feature = "remote")]

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use ferropress_core::error::CoreError;
use ferropress_core::query::{ChangeKind, SubscribeFilter};
use ferropress_core::store::RhypeStore;
use ferropress_core::value::{ObjectId, TypeName, Value};
use ferropress_schema_sdl::FEED_HEARTBEAT_TYPE;
use ferropress_store_conformance::remote_feed::{canary, eventually, heartbeat_rows};
use ferropress_store_conformance::server::RhypedbServer;
use ferropress_store_conformance::{assert_quiet, fields, s};
use ferropress_store_remote::RemoteStore;

/// How long the polling assertions below wait.
const WITHIN: Duration = Duration::from_secs(10);

async fn fast_canary_store(server: &RhypedbServer) -> RemoteStore {
    server
        .connect_with(canary(Duration::from_millis(100), Duration::from_secs(5)))
        .await
}

/// The highest `beat` any heartbeat row holds.
async fn highest_beat(store: &RemoteStore) -> u64 {
    heartbeat_rows(store)
        .await
        .iter()
        .filter_map(|row| match row.get("beat") {
            Some(Value::U64(n)) => Some(*n),
            _ => None,
        })
        .max()
        .unwrap_or(0)
}

/// Two instances share a server, each with a fast canary. Their heartbeats
/// demonstrably flow (rows exist and their beats climb), yet neither feed
/// yields a single event, whatever it subscribed to: not its own beats, not
/// the other instance's, and not under a filter that names the heartbeat type
/// or a kind the heartbeats have.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn heartbeats_never_reach_a_consumer() {
    let server = RhypedbServer::start();
    let a = fast_canary_store(&server).await;
    let b = fast_canary_store(&server).await;
    let mut everything_a = a
        .subscribe(SubscribeFilter::default())
        .await
        .expect("subscribe");
    let mut everything_b = b
        .subscribe(SubscribeFilter::default())
        .await
        .expect("subscribe");
    let mut heartbeat_updates = b
        .subscribe(SubscribeFilter {
            type_name: Some(TypeName::from(FEED_HEARTBEAT_TYPE)),
            object_id: None,
            kinds: vec![ChangeKind::Update],
            exclude_origin: None,
        })
        .await
        .expect("subscribe");

    eventually("several canary rounds", WITHIN, async || {
        heartbeat_rows(&a).await.len() >= 3 && highest_beat(&a).await >= 5
    })
    .await;
    let quiet = Duration::from_millis(500);
    assert_quiet(&mut everything_a, quiet).await;
    assert_quiet(&mut everything_b, quiet).await;
    assert_quiet(&mut heartbeat_updates, quiet).await;
}

/// This host's wall clock as a `DateTime` (epoch milliseconds).
fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock after 1970")
        .as_millis() as i64
}

/// Plant a heartbeat row for `feed`, as an instance would have written it.
async fn plant(store: &RemoteStore, feed: &str, beat_at: i64, stale_at: Option<i64>) -> ObjectId {
    let mut row = fields([
        ("feed", s(feed)),
        ("beat", Value::U64(9)),
        ("beat_at", Value::DateTime(beat_at)),
    ]);
    if let Some(at) = stale_at {
        row.insert("stale_at".to_owned(), Value::DateTime(at));
    }
    store
        .create(&TypeName::from(FEED_HEARTBEAT_TYPE), row)
        .await
        .expect("plant a heartbeat row")
}

/// Each row carries when it goes stale, set by the instance that wrote it, and
/// a sweeping instance goes by that, not by its own window: a row whose
/// `stale_at` passed goes even though it was beaten just now, and a row whose
/// writer gave it a long window stays although its last beat is far older than
/// the sweeper's own window (instances with different canary settings must not
/// delete each other's live rows). A row from before `stale_at` existed is
/// judged by its `beat_at` against the sweeper's window, so a fresh one stays.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn each_row_goes_stale_when_its_writer_said() {
    let server = RhypedbServer::start();
    let direct = server.connect().await;
    let now = now_ms();
    let hour = 3_600_000;
    let expired = plant(&direct, "expired", now, Some(now - 1_000)).await;
    let patient = plant(&direct, "slow-canary", now - hour, Some(now + hour)).await;
    let unmarked = plant(&direct, "older-build", now, None).await;

    let live = fast_canary_store(&server).await;
    let _feed = live
        .subscribe(SubscribeFilter::default())
        .await
        .expect("subscribe");
    let heartbeat = TypeName::from(FEED_HEARTBEAT_TYPE);
    let swept = async |id: ObjectId| {
        matches!(
            direct.get(&heartbeat, id).await,
            Err(CoreError::NotFound { .. })
        )
    };
    eventually("the expired row to be swept", WITHIN, async || {
        swept(expired).await
    })
    .await;
    // The sweep that took `expired` may still be deleting; once a row
    // planted after it is swept too, that sweep has certainly finished.
    let later = plant(&direct, "expired-later", now_ms(), Some(now_ms() - 1_000)).await;
    eventually("the later expired row to be swept", WITHIN, async || {
        swept(later).await
    })
    .await;
    for (what, id) in [("slow canary's", patient), ("older build's", unmarked)] {
        if let Err(e) = direct.get(&heartbeat, id).await {
            panic!("the {what} live row was swept: {e}");
        }
    }

    // The live feed's own row carries its writer's window: `canary` gives
    // `interval + timeout + 60s`.
    let window = (Duration::from_millis(100) + Duration::from_secs(5) + Duration::from_secs(60))
        .as_millis() as i64;
    let planted = [patient, unmarked];
    let own = heartbeat_rows(&direct)
        .await
        .into_iter()
        .find(|row| !planted.contains(&row.id))
        .expect("the live feed's own row");
    match (own.get("beat_at"), own.get("stale_at")) {
        (Some(Value::DateTime(beat_at)), Some(Value::DateTime(stale_at))) => {
            assert_eq!(stale_at - beat_at, window, "{own:?}");
        }
        _ => panic!("the live feed's row lacks beat_at or stale_at: {own:?}"),
    }
}

/// A row whose feed died without deleting it is deleted by a live feed's
/// canary: here one written before rows carried `stale_at`, its `beat_at`
/// long past.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_dead_feeds_row_is_swept() {
    let server = RhypedbServer::start();
    let direct = server.connect().await;
    let hour_ago = now_ms() - 3_600_000;
    let heartbeat = TypeName::from(FEED_HEARTBEAT_TYPE);
    let dead = direct
        .create(
            &heartbeat,
            fields([
                ("feed", s("a-feed-that-died")),
                ("beat", Value::U64(9)),
                ("beat_at", Value::DateTime(hour_ago)),
            ]),
        )
        .await
        .expect("plant a stale heartbeat row");

    let live = fast_canary_store(&server).await;
    let _feed = live
        .subscribe(SubscribeFilter::default())
        .await
        .expect("subscribe");
    eventually("the stale row to be swept", WITHIN, async || {
        matches!(
            direct.get(&heartbeat, dead).await,
            Err(CoreError::NotFound { .. })
        )
    })
    .await;
    // The live feed's own row stays.
    eventually("the live feed's row", WITHIN, async || {
        heartbeat_rows(&direct).await.len() == 1
    })
    .await;
}

/// A feed whose consumer drops the stream deletes its own row on the way out.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_ended_feed_deletes_its_row() {
    let server = RhypedbServer::start();
    let direct = server.connect().await;
    let store = fast_canary_store(&server).await;
    let feed = store
        .subscribe(SubscribeFilter::default())
        .await
        .expect("subscribe");
    eventually("the feed's heartbeat row", WITHIN, async || {
        !heartbeat_rows(&direct).await.is_empty()
    })
    .await;

    drop(feed);
    eventually("the ended feed's row to be deleted", WITHIN, async || {
        heartbeat_rows(&direct).await.is_empty()
    })
    .await;
}
