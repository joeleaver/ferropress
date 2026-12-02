//! The conformance suite against the remote adapter, each test on its own
//! real `rhypedb-server` child (temp data dir, ephemeral ports), plus the
//! remote store's own pins: its documented gaps (rhypedb#68, `restrict`, the
//! create_batch embedding gap of rhypedb#64) and a feed that survives a server
//! restart.
//!
//! Runs only with the `remote` feature, which CI's remote-conformance job
//! enables; with it on, a missing server binary fails every test.
#![cfg(feature = "remote")]

use std::sync::Arc;
use std::time::Duration;

use ferropress_core::error::CoreError;
use ferropress_core::plugin_caps::{ContentReader, ContentWriter};
use ferropress_core::query::{ChangeKind, Compare, Edge, FeedEvent, FilterSpec, SubscribeFilter};
use ferropress_core::store::RhypeStore;
use ferropress_core::value::{FieldMap, TypeName};
use ferropress_core::{PAGE_TYPE, POST_TYPE};
use ferropress_store_conformance::cases::{crud, feed, filter, links, origin, ports, vector};
use ferropress_store_conformance::server::RhypedbServer;
use ferropress_store_conformance::{fields, next_event, s};
use ferropress_store_remote::RemoteOptions;

/// One `#[tokio::test]` per shared case, each against a fresh server.
macro_rules! shared_cases {
    ($($module:ident :: $case:ident),* $(,)?) => {
        $(
            #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
            async fn $case() {
                let server = RhypedbServer::start();
                let store = server.connect().await;
                $module::$case(&store).await;
            }
        )*
    };
}

shared_cases!(
    crud::create_get_update_round_trip,
    crud::missing_objects_are_not_found,
    crud::unknown_type_is_not_found,
    crud::batches_get_many_and_scan,
    crud::unique_violation,
    crud::type_mismatch,
    links::undeclared_edge_field_is_refused,
    crud::seed_twice_leaves_one_copy,
    links::to_many_links_and_traversal,
    links::to_one_link_and_missing_source,
    filter::comparison_operators,
    filter::string_equality_and_limit,
    feed::create_update_delete_events,
    feed::kind_filter,
    feed::exclude_origin_keeps_untagged_writes,
);

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn sync_plugin_ports() {
    let server = RhypedbServer::start();
    let store = Arc::new(server.connect().await);
    let published = ports::seed(store.as_ref()).await;
    let sync = Arc::clone(&store);
    let stub = tokio::task::spawn_blocking(move || {
        ports::content_reader(sync.as_ref(), published);
        ports::plugin_settings(sync.as_ref());
        ports::content_writer(sync.as_ref())
    })
    .await
    .expect("sync cases");
    ports::content_writer_effects(store.as_ref(), stub).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn plugin_writes_carry_their_origin() {
    let server = RhypedbServer::start();
    let store = Arc::new(server.connect().await);
    origin::plugin_writes_carry_their_origin(store).await;
}

/// Gap rhypedb#68: `Page.parent` is one of two Page→Page links, and the wire's
/// `.link(target)` cannot name the field, so the adapter refuses explicitly
/// rather than letting the server pick one.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn page_parent_link_is_refused_naming_the_gap() {
    let server = RhypedbServer::start();
    let store = server.connect().await;
    let page = TypeName::from(PAGE_TYPE);
    let parent = store
        .create(&page, fields([("slug", s("parent"))]))
        .await
        .expect("parent");
    let child = store
        .create(&page, fields([("slug", s("child"))]))
        .await
        .expect("child");
    let edge = Edge {
        type_name: page,
        id: child,
        field: "parent".to_owned(),
    };
    match store.link(&edge, parent, FieldMap::new()).await {
        Err(CoreError::Store(msg)) => assert!(msg.contains("rhypedb#68"), "{msg}"),
        other => panic!("expected the rhypedb#68 refusal, got {other:?}"),
    }
    assert!(store.get_links(&edge).await.expect("get_links").is_empty());
}

/// `restrict` has no query-language form: an explicit error, never a silently
/// unrestricted search.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn vector_search_with_restrict_is_refused() {
    let server = RhypedbServer::start();
    let store = server.connect().await;
    let mut q = vector::query("anything", 3);
    q.restrict = Some(Vec::new());
    match store.vector_search(q).await {
        Err(CoreError::Store(msg)) => assert!(msg.contains("restrict"), "{msg}"),
        other => panic!("expected the restrict refusal, got {other:?}"),
    }
}

/// A top-level JSON null has no query-language literal: the write is refused
/// explicitly, never stored as a field-level Null that reads back differently.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn json_null_write_is_refused() {
    let server = RhypedbServer::start();
    let store = server.connect().await;
    match crud::json_null_write(&store).await {
        Err(CoreError::Store(msg)) => assert!(msg.contains("JSON null"), "{msg}"),
        other => panic!("expected the JSON-null refusal, got {other:?}"),
    }
}

/// Real semantic search through the server's own embedder: single-object
/// creates and updates (Ferropress's write paths) are embedded server-side.
/// Then the create_batch gap (rhypedb#64, until #69 lands upstream) is pinned:
/// once a later single-created post is searchable, a batch-created one is still
/// absent. Both live in one test so a cold model download happens once.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn vector_search() {
    let server = RhypedbServer::start();
    let store = server.connect().await;
    let (fox, tax) = vector::single_writes_are_searchable(&store).await;

    let post = TypeName::from(POST_TYPE);
    let batched = store
        .create_batch(
            &post,
            vec![fields([
                ("slug", s("batched")),
                (
                    "plaintext",
                    s("Volcanic eruptions and flowing lava fields."),
                ),
            ])],
        )
        .await
        .expect("batch");
    let single = store
        .create(
            &post,
            fields([
                ("slug", s("single")),
                (
                    "plaintext",
                    s("Volcanoes erupting with rivers of molten lava."),
                ),
            ]),
        )
        .await
        .expect("single");
    let q = vector::query("volcano lava eruption", 10);
    let hits = vector::search_until(&store, &q, |h| h.iter().any(|hit| hit.id == single)).await;
    let ids: Vec<_> = hits.iter().map(|h| h.id).collect();
    assert!(ids.contains(&fox) && ids.contains(&tax), "{hits:?}");
    assert!(
        !ids.contains(&batched[0]),
        "a create_batch row is now embedded server-side: rhypedb#64/#69 has landed, so \
         drop this pin and the gap from the store-remote docs ({hits:?})"
    );
}

/// The feed survives the server: killed and restarted on the same data, the
/// subscriber sees `Resync` (changes may have been missed), then live changes
/// again; and the first write after the restart succeeds although every pooled
/// connection died with the old process.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn feed_resyncs_after_a_server_restart() {
    let mut server = RhypedbServer::start();
    let store = server
        .connect_with(RemoteOptions {
            reconnect_initial: Duration::from_millis(50),
            reconnect_max: Duration::from_millis(250),
            ..RemoteOptions::default()
        })
        .await;
    let post = TypeName::from(POST_TYPE);
    let mut feed = store
        .subscribe(SubscribeFilter {
            type_name: Some(post.clone()),
            object_id: None,
            kinds: Vec::new(),
            exclude_origin: None,
        })
        .await
        .expect("subscribe");
    let before = store
        .create(&post, fields([("slug", s("before"))]))
        .await
        .expect("create before");
    match next_event(&mut feed).await {
        FeedEvent::Change(c) => assert_eq!(c.object_id, before),
        other => panic!("expected the first create, got {other:?}"),
    }

    server.kill();
    server.start_again();
    match next_event(&mut feed).await {
        FeedEvent::Resync { .. } => {}
        other => panic!("expected Resync after the restart, got {other:?}"),
    }

    let after = store
        .create(&post, fields([("slug", s("after"))]))
        .await
        .expect("the first write after a restart goes through");
    // One outage, one Resync: the feed's recovery retired the pooled
    // connections from before it, so this write dialled afresh instead of
    // failing on a dead one and making the feed resync again.
    match next_event(&mut feed).await {
        FeedEvent::Change(c) => {
            assert_eq!((c.kind, c.object_id), (ChangeKind::Create, after));
        }
        other => panic!("expected the post-restart create, got {other:?}"),
    }
    let kept = store.get(&post, before).await.expect("data survived");
    assert_eq!(kept.get("slug"), Some(&s("before")));
}

/// A server that comes back with another schema is caught on the redial: the
/// schema is checked again before the new connection is used, so requests fail
/// with the diff (async and sync ports alike) instead of writing into it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_redial_rechecks_the_schema() {
    let mut server = RhypedbServer::start();
    let store = Arc::new(
        server
            .connect_with(RemoteOptions {
                reconnect_initial: Duration::from_millis(50),
                reconnect_max: Duration::from_millis(250),
                ..RemoteOptions::default()
            })
            .await,
    );
    let post = TypeName::from(POST_TYPE);
    let id = store
        .create(&post, fields([("slug", s("kept"))]))
        .await
        .expect("create");

    server.kill();
    let extended = format!(
        "{}\ntype Intruder {{ name: String }}\n",
        ferropress_schema_sdl::schema_sdl()
    );
    server.write_schema(&extended);
    server.start_again();

    let differs = |e: &CoreError| matches!(e, CoreError::Store(m) if m.contains("differs") && m.contains("Intruder"));
    let err = store.get(&post, id).await.expect_err("a changed schema");
    assert!(differs(&err), "{err:?}");
    let sync = Arc::clone(&store);
    let err = tokio::task::spawn_blocking(move || sync.lookup_published_slug("kept"))
        .await
        .expect("sync port")
        .expect_err("a changed schema on the sync port too");
    assert!(differs(&err), "{err:?}");
}

/// The request path rides out a restart: reads and writes issued (async and
/// sync) while the server is down redial with backoff and complete once it is
/// back, each write applied exactly once; pooled connections that died with
/// the old process are replaced transparently.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn requests_ride_out_a_server_restart() {
    let mut server = RhypedbServer::start();
    let store = Arc::new(
        server
            .connect_with(RemoteOptions {
                reconnect_initial: Duration::from_millis(50),
                reconnect_max: Duration::from_millis(250),
                ..RemoteOptions::default()
            })
            .await,
    );
    let post = TypeName::from(POST_TYPE);
    let published = ports::seed(store.as_ref()).await;
    // Fill the pool and the sync connection, so the restart leaves them stale.
    for _ in 0..4 {
        store.get(&post, published).await.expect("warm the pool");
    }
    let sync = Arc::clone(&store);
    tokio::task::spawn_blocking(move || ports::plugin_settings(sync.as_ref()))
        .await
        .expect("warm the sync connection");

    server.kill();
    let read = tokio::spawn({
        let store = Arc::clone(&store);
        let post = post.clone();
        async move { store.get(&post, published).await }
    });
    let write = tokio::spawn({
        let store = Arc::clone(&store);
        let post = post.clone();
        async move {
            store
                .create(&post, fields([("slug", s("during-outage"))]))
                .await
        }
    });
    let sync_read = tokio::task::spawn_blocking({
        let store = Arc::clone(&store);
        move || store.lookup_published_slug("live")
    });
    let sync_write = tokio::task::spawn_blocking({
        let store = Arc::clone(&store);
        move || store.create_page_stub("outage-stub", "Outage")
    });
    tokio::time::sleep(Duration::from_millis(500)).await;
    for (name, finished) in [
        ("read", read.is_finished()),
        ("write", write.is_finished()),
        ("sync read", sync_read.is_finished()),
        ("sync write", sync_write.is_finished()),
    ] {
        assert!(!finished, "the {name} gave up while the server was down");
    }

    server.start_again();
    let got = read.await.expect("join").expect("read after restart");
    assert_eq!(got.id, published);
    let created = write.await.expect("join").expect("write after restart");
    let hit = sync_read
        .await
        .expect("join")
        .expect("sync read after restart");
    assert_eq!(hit.map(|h| h.id), Some(published.0));
    let stub = sync_write
        .await
        .expect("join")
        .expect("sync write after restart");

    let ids_with_slug = |type_name: &'static str, slug: &'static str| {
        let store = Arc::clone(&store);
        async move {
            store
                .filter(FilterSpec {
                    type_name: TypeName::from(type_name),
                    field: "slug".to_owned(),
                    op: Compare::Eq,
                    value: s(slug),
                    limit: None,
                })
                .await
                .expect("filter")
                .into_iter()
                .map(|o| o.id.0)
                .collect::<Vec<_>>()
        }
    };
    assert_eq!(
        ids_with_slug(POST_TYPE, "during-outage").await,
        vec![created.0]
    );
    assert_eq!(ids_with_slug(PAGE_TYPE, "outage-stub").await, vec![stub]);
}
