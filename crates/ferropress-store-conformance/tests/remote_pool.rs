//! The remote store's connection pool (a semaphore of `pool_size` permits plus
//! a free list of idle connections): it never opens more connections than its
//! size, and a request cancelled mid-flight gives its permit back.
//!
//! The store connects through a [`BlackHoleProxy`], which counts the
//! connections it accepts and can stall one.
//!
//! Runs only with the `remote` feature (see `remote.rs`).
#![cfg(feature = "remote")]

use std::sync::Arc;
use std::time::Duration;

use ferropress_core::POST_TYPE;
use ferropress_core::store::RhypeStore;
use ferropress_core::value::TypeName;
use ferropress_store_conformance::proxy::BlackHoleProxy;
use ferropress_store_conformance::remote_feed::{connect_through, create_post, quick};
use ferropress_store_conformance::server::RhypedbServer;
use ferropress_store_remote::RemoteOptions;

/// Many more concurrent requests than permits: they queue for the permits and
/// share the connections, so the proxy never sees more than `pool_size`.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_pool_never_grows_past_its_size() {
    let server = RhypedbServer::start();
    let proxy = BlackHoleProxy::start(&server.tcp_addr()).await;
    let store = Arc::new(
        connect_through(
            &proxy,
            &server,
            quick(RemoteOptions {
                pool_size: 2,
                ..RemoteOptions::default()
            }),
        )
        .await,
    );
    let post = create_post(&store, "shared").await;

    let mut requests = Vec::new();
    for _ in 0..32 {
        let store = Arc::clone(&store);
        requests.push(tokio::spawn(async move {
            for _ in 0..4 {
                store
                    .get(&TypeName::from(POST_TYPE), post)
                    .await
                    .expect("read");
            }
        }));
    }
    for request in requests {
        request.await.expect("request task");
    }
    let opened = proxy.connection_count();
    assert!(
        (1..=2).contains(&opened),
        "a pool of 2 opened {opened} connections"
    );
}

/// With one permit, a request stalled on a black-holed connection is
/// cancelled (its future dropped). Its permit must come back: the next
/// request dials a fresh connection and completes, rather than waiting forever
/// for a permit nobody holds.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_cancelled_request_gives_its_permit_back() {
    let server = RhypedbServer::start();
    let proxy = BlackHoleProxy::start(&server.tcp_addr()).await;
    let store = connect_through(
        &proxy,
        &server,
        quick(RemoteOptions {
            pool_size: 1,
            // Far longer than the test: the stalled request never fails by
            // itself, so only cancelling it ends it.
            request_timeout: Duration::from_secs(600),
            ..RemoteOptions::default()
        }),
    )
    .await;
    let post = create_post(&store, "kept").await;
    let posts = TypeName::from(POST_TYPE);

    proxy.black_hole_existing();
    let stalled = tokio::time::timeout(Duration::from_millis(300), store.get(&posts, post)).await;
    assert!(
        stalled.is_err(),
        "the read on the black-holed connection must stall"
    );

    let next = tokio::time::timeout(Duration::from_secs(10), store.get(&posts, post))
        .await
        .expect("the cancelled request's permit came back")
        .expect("read on a fresh connection");
    assert_eq!(next.id, post);
    // The cancelled request's connection was dropped, not returned: exactly
    // one more connection was dialled.
    assert_eq!(proxy.connection_count(), 2);
}

/// `get_many` of no ids answers at once without a round trip: with every
/// connection to the server black-holed, it still returns empty, and no
/// connection is dialled for it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_empty_get_many_needs_no_round_trip() {
    let server = RhypedbServer::start();
    let proxy = BlackHoleProxy::start(&server.tcp_addr()).await;
    let store = connect_through(&proxy, &server, quick(RemoteOptions::default())).await;
    proxy.black_hole_existing();
    proxy.set_black_hole_new(true);
    let opened = proxy.connection_count();

    let got = tokio::time::timeout(
        Duration::from_secs(5),
        store.get_many(&TypeName::from(POST_TYPE), &[]),
    )
    .await
    .expect("an empty get_many must not wait on the server")
    .expect("an empty get_many");
    assert!(got.is_empty());
    assert_eq!(proxy.connection_count(), opened);
}
