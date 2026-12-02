//! The remote change feed notices a subscription that silently stopped
//! delivering, and only that.
//!
//! A [`BlackHoleProxy`] sits between the store and a real `rhypedb-server`. A
//! black-holed connection stops forwarding but keeps both sockets open, so no
//! read or write ever errors and no EOF arrives: the flow just goes quiet,
//! exactly like one a NAT or load balancer dropped for idling, or whose peer
//! vanished. The feed's end-to-end canary must catch it; a request-side redial
//! must not, by itself, make the feed resync.
//!
//! Writes another instance makes go through a second store connected directly
//! to the server, so they commit while the proxied feed cannot see them.
//!
//! Runs only with the `remote` feature (see `remote.rs`).
#![cfg(feature = "remote")]

use std::time::Duration;

use ferropress_core::POST_TYPE;
use ferropress_core::query::FeedEvent;
use ferropress_core::store::RhypeStore;
use ferropress_core::value::TypeName;
use ferropress_store_conformance::proxy::BlackHoleProxy;
use ferropress_store_conformance::remote_feed::{
    assert_live_again, canary, connect_through, create_post, eventually, heartbeat_rows, post_feed,
    quick,
};
use ferropress_store_conformance::server::RhypedbServer;
use ferropress_store_conformance::{assert_quiet, next_event, s};
use ferropress_store_remote::RemoteOptions;

/// The canary's deadline for the tests that expect a round to fail.
const CANARY_TIMEOUT: Duration = Duration::from_millis(500);

/// Only the subscription's own flow is dropped (the middlebox case: its idle
/// flow expired), while every other connection to the server keeps working.
/// Instance A's write must still lead to a `Resync` on instance B, within one
/// canary round.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_subscription_cut_off_alone_is_caught_by_the_canary() {
    let server = RhypedbServer::start();
    let proxy = BlackHoleProxy::start(&server.tcp_addr()).await;
    let b = connect_through(
        &proxy,
        &server,
        quick(canary(Duration::from_millis(300), CANARY_TIMEOUT)),
    )
    .await;
    let a = server.connect().await;
    let mut feed = post_feed(&b).await;
    // rhypedb-client opens a subscription on a connection of its own, dialled
    // last: the newest connection is the subscription's.
    proxy.black_hole_connection(proxy.connection_count() - 1);

    create_post(&a, "missed").await;
    match next_event(&mut feed).await {
        FeedEvent::Resync { reason } => assert!(reason.contains("canary"), "{reason}"),
        other => panic!("expected Resync for the missed write, got {other:?}"),
    }
    assert_live_again(&mut feed, &a).await;
}

/// The whole path goes dark (every connection, new ones too). Heartbeat
/// writes fail meanwhile, which proves nothing either way; once the path heals
/// the first heartbeat that is written does not arrive on the dead
/// subscription, and the feed resubscribes and reports the gap.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_dark_path_is_caught_by_the_canary_once_it_heals() {
    let server = RhypedbServer::start();
    let proxy = BlackHoleProxy::start(&server.tcp_addr()).await;
    let b = connect_through(
        &proxy,
        &server,
        quick(RemoteOptions {
            request_timeout: Duration::from_millis(500),
            reconnect_deadline: Duration::from_secs(1),
            ..canary(Duration::from_millis(200), CANARY_TIMEOUT)
        }),
    )
    .await;
    let a = server.connect().await;
    let mut feed = post_feed(&b).await;

    proxy.set_black_hole_new(true);
    proxy.black_hole_existing();
    create_post(&a, "missed").await;
    // Long enough for heartbeat writes to fail.
    tokio::time::sleep(Duration::from_secs(2)).await;
    proxy.set_black_hole_new(false);

    match next_event(&mut feed).await {
        FeedEvent::Resync { reason } => assert!(reason.contains("canary"), "{reason}"),
        other => panic!("expected Resync for the missed write, got {other:?}"),
    }
    assert_live_again(&mut feed, &a).await;
}

/// Only the pool's idle connection is dropped (reaped by a middlebox); the
/// subscription is fine. A read meets the dead connection, times out and
/// redials. The redial runs a canary round at once (the timer alone would not
/// run one for an hour), the round passes, and the feed does NOT resync: a
/// redial on the request side is no evidence the feed missed anything.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_pool_redial_with_a_healthy_subscription_does_not_resync() {
    let server = RhypedbServer::start();
    let proxy = BlackHoleProxy::start(&server.tcp_addr()).await;
    let b = connect_through(
        &proxy,
        &server,
        quick(RemoteOptions {
            request_timeout: Duration::from_millis(500),
            ..canary(Duration::from_secs(3600), Duration::from_secs(5))
        }),
    )
    .await;
    let a = server.connect().await;
    let existing = create_post(&b, "existing").await;
    // The store's pooled connections are all open by now; the subscription's
    // is the next one.
    let pooled = proxy.connection_count();
    let mut feed = post_feed(&b).await;
    for index in 0..pooled {
        proxy.black_hole_connection(index);
    }

    let got = b
        .get(&TypeName::from(POST_TYPE), existing)
        .await
        .expect("the read redials past the dead pooled connection");
    assert_eq!(got.get("slug"), Some(&s("existing")));
    // The redial's canary round ran: the feed's heartbeat row exists.
    eventually(
        "the redial's canary round",
        Duration::from_secs(10),
        async || !heartbeat_rows(&a).await.is_empty(),
    )
    .await;
    assert_quiet(&mut feed, Duration::from_secs(1)).await;
    assert_live_again(&mut feed, &a).await;
}

/// The pool's connection and the subscription are both cut off. The read's
/// redial runs a canary round at once, and that round finds the subscription
/// dead long before the (hour-long) timer would.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_pool_redial_runs_a_canary_round_that_catches_a_dead_subscription() {
    let server = RhypedbServer::start();
    let proxy = BlackHoleProxy::start(&server.tcp_addr()).await;
    let b = connect_through(
        &proxy,
        &server,
        quick(RemoteOptions {
            request_timeout: Duration::from_millis(500),
            ..canary(Duration::from_secs(3600), CANARY_TIMEOUT)
        }),
    )
    .await;
    let a = server.connect().await;
    let existing = create_post(&b, "existing").await;
    let mut feed = post_feed(&b).await;

    proxy.black_hole_existing();
    create_post(&a, "missed").await;
    let got = b
        .get(&TypeName::from(POST_TYPE), existing)
        .await
        .expect("the read redials past the dead pooled connection");
    assert_eq!(got.get("slug"), Some(&s("existing")));

    match next_event(&mut feed).await {
        FeedEvent::Resync { reason } => assert!(reason.contains("canary"), "{reason}"),
        other => panic!("expected Resync for the missed write, got {other:?}"),
    }
    assert_live_again(&mut feed, &a).await;
}
