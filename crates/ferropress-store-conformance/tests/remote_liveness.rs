//! The remote change feed notices a half-open connection.
//!
//! A [`BlackHoleProxy`] sits between the store and a real `rhypedb-server`. It
//! stops forwarding but keeps both sockets open, so no read or write ever
//! errors and no EOF arrives: the subscription just goes quiet, exactly like a
//! connection whose peer vanished. Without a liveness check, or a reaction to
//! the request side redialling, the feed would wait on it forever and never
//! report the writes it missed.
//!
//! Writes during the outage go through a second store connected directly to
//! the server, so they commit while the proxied feed cannot see them.
//!
//! Runs only with the `remote` feature (see `remote.rs`).
#![cfg(feature = "remote")]

use std::time::Duration;

use futures_util::stream::BoxStream;

use ferropress_core::POST_TYPE;
use ferropress_core::query::{ChangeKind, FeedEvent, SubscribeFilter};
use ferropress_core::store::RhypeStore;
use ferropress_core::value::{ObjectId, TypeName};
use ferropress_store_conformance::proxy::BlackHoleProxy;
use ferropress_store_conformance::server::RhypedbServer;
use ferropress_store_conformance::{fields, next_event, s};
use ferropress_store_remote::{RemoteOptions, RemoteStore};

/// Fast redials, so a test spends its time on the behaviour under test.
fn quick(opts: RemoteOptions) -> RemoteOptions {
    RemoteOptions {
        connect_timeout: Duration::from_secs(1),
        reconnect_initial: Duration::from_millis(50),
        reconnect_max: Duration::from_millis(250),
        ..opts
    }
}

async fn connect_through(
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

async fn post_feed(store: &RemoteStore) -> BoxStream<'static, FeedEvent> {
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

async fn create_post(store: &RemoteStore, slug: &str) -> ObjectId {
    store
        .create(&TypeName::from(POST_TYPE), fields([("slug", s(slug))]))
        .await
        .expect("create a post")
}

/// After the `Resync`, the feed is live again: the next write arrives.
async fn assert_live_again(feed: &mut BoxStream<'static, FeedEvent>, direct: &RemoteStore) {
    let after = create_post(direct, "after").await;
    match next_event(feed).await {
        FeedEvent::Change(c) => assert_eq!((c.kind, c.object_id), (ChangeKind::Create, after)),
        other => panic!("expected the create after the outage, got {other:?}"),
    }
}

/// The whole path goes dark (every connection, new ones too) while the
/// subscription is quiet: the liveness probe notices, and once the path heals
/// the feed resubscribes and reports the gap.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_dark_path_is_caught_by_the_liveness_probe() {
    let server = RhypedbServer::start();
    let proxy = BlackHoleProxy::start(&server.tcp_addr()).await;
    let store = connect_through(
        &proxy,
        &server,
        quick(RemoteOptions {
            request_timeout: Duration::from_secs(1),
            liveness_interval: Duration::from_millis(200),
            liveness_timeout: Duration::from_millis(300),
            ..RemoteOptions::default()
        }),
    )
    .await;
    let direct = server.connect().await;
    let mut feed = post_feed(&store).await;

    proxy.set_black_hole_new(true);
    proxy.black_hole_existing();
    create_post(&direct, "missed").await;
    // Long enough for several failed probes and resubscribe attempts.
    tokio::time::sleep(Duration::from_secs(2)).await;
    proxy.set_black_hole_new(false);

    match next_event(&mut feed).await {
        FeedEvent::Resync { reason } => assert!(reason.contains("liveness"), "{reason}"),
        other => panic!("expected Resync for the missed write, got {other:?}"),
    }
    assert_live_again(&mut feed, &direct).await;
}

/// Only the connections open now go dark; new ones work. The probe runs too
/// rarely to notice, but a request on the pool meets the dead connection,
/// times out and redials, and that redial tells the feed to resubscribe.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_pool_redial_resubscribes_the_feed() {
    let server = RhypedbServer::start();
    let proxy = BlackHoleProxy::start(&server.tcp_addr()).await;
    let store = connect_through(
        &proxy,
        &server,
        quick(RemoteOptions {
            request_timeout: Duration::from_millis(500),
            liveness_interval: Duration::from_secs(3600),
            ..RemoteOptions::default()
        }),
    )
    .await;
    let direct = server.connect().await;
    let existing = create_post(&store, "existing").await;
    let mut feed = post_feed(&store).await;

    proxy.black_hole_existing();
    create_post(&direct, "missed").await;
    let got = store
        .get(&TypeName::from(POST_TYPE), existing)
        .await
        .expect("the read redials past the dead pooled connection");
    assert_eq!(got.get("slug"), Some(&s("existing")));

    match next_event(&mut feed).await {
        FeedEvent::Resync { reason } => assert!(reason.contains("redialled"), "{reason}"),
        other => panic!("expected Resync for the missed write, got {other:?}"),
    }
    assert_live_again(&mut feed, &direct).await;
}
