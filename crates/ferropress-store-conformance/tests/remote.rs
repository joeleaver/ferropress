//! The conformance suite against the remote adapter, each test on its own
//! real `rhypedb-server` child (temp data dir, ephemeral ports), plus the
//! remote store's own pins: its documented gaps (`restrict`, a top-level JSON
//! null), real server-side vector search, and a feed that survives a server
//! restart.
//!
//! Runs only with the `remote` feature, which CI's remote-conformance job
//! enables; with it on, a missing server binary fails every test.
#![cfg(feature = "remote")]

use std::sync::Arc;
use std::time::Duration;

use ferropress_core::error::CoreError;
use ferropress_core::plugin_caps::{ContentReader, ContentWriter};
use ferropress_core::query::{ChangeKind, Compare, FeedEvent, FilterSpec, SubscribeFilter};
use ferropress_core::store::RhypeStore;
use ferropress_core::value::TypeName;
use ferropress_core::{PAGE_TYPE, POST_TYPE};
use ferropress_store_conformance::cases::{
    author_slug, bootstrap, crud, feed, filter, form_usage, links, media_usage, origin, ports,
    publish, redirects, seed, txn, txn_links, typography, vector,
};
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
    crud::retired_ids_stay_retired,
    crud::retired_batches_stay_retired,
    links::undeclared_edge_field_is_refused,
    seed::fresh_store_is_seeded_once,
    seed::deleted_or_rekeyed_default_stays_gone,
    seed::unmarked_seed_is_completed,
    bootstrap::fresh_store_gets_one_admin,
    bootstrap::existing_user_is_left_alone,
    bootstrap::interrupted_bootstrap_is_finished,
    bootstrap::claim_for_another_username_creates_nothing,
    bootstrap::claim_left_beside_a_user_is_dropped,
    bootstrap::emptied_store_bootstraps_a_new_username,
    publish::backfill_dates_only_undated_published_rows,
    author_slug::backfill_gives_each_account_a_free_slug_from_its_display_name,
    typography::wordpress_import_turns_curling_on_once,
    typography::a_stored_typography_setting_is_left_alone,
    typography::a_site_not_from_wordpress_stays_unset,
    redirects::backfill_rewrites_decoded_redirect_rows_once,
    redirects::backfill_moves_a_row_waiting_on_another_old_row,
    links::to_many_links_and_traversal,
    links::to_one_link_and_missing_source,
    links::same_target_relations_link_by_field,
    links::inverse_fields_are_not_linkable,
    filter::comparison_operators,
    filter::string_equality_and_limit,
    feed::create_update_delete_events,
    feed::kind_filter,
    feed::exclude_origin_keeps_untagged_writes,
    feed::links_put_no_event_on_the_feed,
    feed::head_covers_every_returned_write,
    txn::all_of_it_applies,
    txn::a_failing_operation_writes_nothing,
    txn::a_failing_guard_writes_nothing,
    txn::a_guard_on_a_missing_row_is_a_conflict,
    txn::a_malformed_guard_is_refused,
    txn::racing_transactions_exactly_one_wins,
    txn::racing_creates_of_one_unique_value_exactly_one_wins,
    txn::concurrent_writers_keep_numbers_dense,
    txn::one_commit_reaches_the_feed_at_one_version,
    txn_links::links_commit_with_the_rows_they_tie,
    txn_links::a_link_to_a_missing_row_writes_nothing,
    txn_links::a_link_naming_no_earlier_create_is_refused,
    txn_links::a_bad_link_writes_nothing,
    media_usage::typed_media_links_deny_the_delete,
    media_usage::a_holder_write_keeps_its_usage_set,
    media_usage::a_created_holder_gets_its_set,
    media_usage::adding_missing_media_writes_nothing,
    media_usage::a_write_on_a_replaced_set_conflicts,
    media_usage::reconcile_backfills_and_settles,
    media_usage::a_save_and_a_delete_never_both_win,
    media_usage::a_delete_between_resolve_and_commit_fails_the_save,
    form_usage::an_embedded_form_is_kept_and_its_rows_cascade,
    form_usage::a_new_embed_needs_an_available_form,
    form_usage::form_reconcile_settles_a_pending_set,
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

/// `restrict` is refused (see the store-remote crate docs): an explicit error,
/// never a silently unrestricted or differently sized search.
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

/// Real semantic search through the server's own embedder. Every write path is
/// embedded server-side: single-object creates and updates, and since the
/// engine enqueues embedding jobs on every committed write (rhypedb#69, fixing
/// #64) `create_batch` rows too. Both live in one test so a cold model download
/// happens once.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn vector_search() {
    let server = RhypedbServer::start();
    let store = server.connect().await;
    let (fox, tax) = vector::single_writes_are_searchable(&store).await;

    let post = TypeName::from(POST_TYPE);
    let batched = store
        .create_batch(
            &post,
            vec![
                fields([
                    ("slug", s("volcano")),
                    (
                        "plaintext",
                        s("Volcanic eruptions and flowing lava fields."),
                    ),
                ]),
                fields([
                    ("slug", s("glacier")),
                    ("plaintext", s("Glaciers carve valleys of ice and snow.")),
                ]),
            ],
        )
        .await
        .expect("batch");
    let q = vector::query("volcano lava eruption", 10);
    let hits = vector::search_until(&store, &q, |h| {
        batched.iter().all(|id| h.iter().any(|hit| hit.id == *id))
    })
    .await;
    let ids: Vec<_> = hits.iter().map(|h| h.id).collect();
    assert!(ids.contains(&fox) && ids.contains(&tax), "{hits:?}");
    assert_eq!(
        hits.first().map(|h| h.id),
        Some(batched[0]),
        "the batch-created volcano post ranks first for a volcano query: {hits:?}"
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

/// Two servers booting against one remote database: two separate connections
/// race the first seed.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn concurrent_first_boots_seed_once() {
    let server = RhypedbServer::start();
    let (a, b) = (server.connect().await, server.connect().await);
    seed::concurrent_first_boots_seed_once(&a, &b).await;
}

/// Servers starting against one remote database race the bootstrap admin over
/// two separate connections.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn concurrent_starts_create_one_admin() {
    let server = RhypedbServer::start();
    let (a, b) = (server.connect().await, server.connect().await);
    bootstrap::concurrent_starts_create_one_admin(&a, &b).await;
}

/// The same race with differently configured servers.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn differently_configured_starts_create_one_admin() {
    let server = RhypedbServer::start();
    let (a, b) = (server.connect().await, server.connect().await);
    bootstrap::differently_configured_starts_create_one_admin(&a, &b).await;
}

/// A start that claims after the admin's start released the claim sees the
/// admin and creates nothing (an owned handle: the case wraps the store).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn late_claimant_after_release_sees_the_admin() {
    let server = RhypedbServer::start();
    let store = server.connect().await;
    bootstrap::late_claimant_after_release_sees_the_admin(Arc::new(store)).await;
}

/// Releasing the claim never deletes a row that has come to hold the claim's
/// old id (an owned handle: the case wraps the store).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn release_never_deletes_a_reused_claim_id() {
    let server = RhypedbServer::start();
    let store = server.connect().await;
    bootstrap::release_never_deletes_a_reused_claim_id(Arc::new(store)).await;
}
