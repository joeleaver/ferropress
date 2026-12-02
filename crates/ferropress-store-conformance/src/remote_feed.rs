//! Helpers for the remote change-feed tests (`tests/remote_liveness.rs`,
//! `tests/remote_heartbeat.rs`, `tests/remote_pool.rs`): stores connected
//! through a [`BlackHoleProxy`], fast canary and redial settings, and polling.

use std::time::Duration;

use futures_util::stream::BoxStream;

use crate::proxy::BlackHoleProxy;
use crate::server::RhypedbServer;
use crate::{fields, next_event, s};
use ferropress_core::POST_TYPE;
use ferropress_core::query::{ChangeKind, FeedEvent, SubscribeFilter};
use ferropress_core::store::RhypeStore;
use ferropress_core::value::{Object, ObjectId, TypeName};
use ferropress_schema_sdl::FEED_HEARTBEAT_TYPE;
use ferropress_store_remote::{RemoteOptions, RemoteStore};

/// Fast redials and a fast canary, so a test spends its time on the behaviour
/// under test. Tests override what they exercise.
pub fn quick(opts: RemoteOptions) -> RemoteOptions {
    RemoteOptions {
        connect_timeout: Duration::from_secs(1),
        reconnect_initial: Duration::from_millis(50),
        reconnect_max: Duration::from_millis(250),
        ..opts
    }
}

/// Canary settings for a test: rounds every `interval`, a beat must arrive
/// within `timeout`, and stale rows are those older than a minute.
pub fn canary(interval: Duration, timeout: Duration) -> RemoteOptions {
    RemoteOptions {
        canary_interval: interval,
        canary_timeout: timeout,
        canary_stale_after: interval + timeout + Duration::from_secs(60),
        ..RemoteOptions::default()
    }
}

pub async fn connect_through(
    proxy: &BlackHoleProxy,
    server: &RhypedbServer,
    opts: RemoteOptions,
) -> RemoteStore {
    match RemoteStore::connect(&proxy.addr(), &server.http_base(), opts).await {
        Ok(store) => store,
        Err(e) => panic!(
            "connecting through the proxy failed: {e}\n{}",
            server.log_tail()
        ),
    }
}

pub async fn post_feed(store: &RemoteStore) -> BoxStream<'static, FeedEvent> {
    store
        .subscribe(SubscribeFilter {
            type_name: Some(TypeName::from(POST_TYPE)),
            object_id: None,
            kinds: Vec::new(),
            exclude_origin: None,
        })
        .await
        .expect("subscribe")
}

pub async fn create_post(store: &RemoteStore, slug: &str) -> ObjectId {
    store
        .create(&TypeName::from(POST_TYPE), fields([("slug", s(slug))]))
        .await
        .expect("create a post")
}

/// The feed is live: the next write arrives.
pub async fn assert_live_again(feed: &mut BoxStream<'static, FeedEvent>, direct: &RemoteStore) {
    let after = create_post(direct, "after").await;
    match next_event(feed).await {
        FeedEvent::Change(c) => assert_eq!((c.kind, c.object_id), (ChangeKind::Create, after)),
        other => panic!("expected the create after the outage, got {other:?}"),
    }
}

/// Every heartbeat row on the server.
pub async fn heartbeat_rows(store: &RemoteStore) -> Vec<Object> {
    store
        .scan(&TypeName::from(FEED_HEARTBEAT_TYPE))
        .await
        .expect("scan the heartbeat rows")
}

/// Poll `cond` every 50ms until it holds, failing after `within`.
pub async fn eventually(what: &str, within: Duration, mut cond: impl AsyncFnMut() -> bool) {
    let deadline = tokio::time::Instant::now() + within;
    while !cond().await {
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out after {within:?} waiting for {what}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}
