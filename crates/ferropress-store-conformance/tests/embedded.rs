//! The conformance suite against the embedded adapter, on disk and in memory,
//! plus the embedded store's own pins (a top-level JSON null round-trips).
//!
//! Every shared case runs against both: the on-disk store is what a site runs
//! on, and the in-memory one ([`EmbeddedStore::open_in_memory`]) is what the
//! rest of the workspace's tests run on, so it must keep the same contract.
//!
//! Vector search has no shared case here: the embedded store refuses it (it
//! builds no vectorizer, because in-process embedding can hang on a missing
//! ONNX runtime, rhypedb#70). The pin below holds it to refusing promptly.
//! Real vector search is covered against the server in `remote.rs`.

use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

use ferropress_core::error::CoreError;
use ferropress_core::store::RhypeStore;
use ferropress_store_conformance::cases::{
    author_slug, bootstrap, crud, feed, filter, form_usage, links, media_usage, origin, ports,
    publish, redirects, seed, txn, txn_links, typography, vector,
};
use ferropress_store_embedded::EmbeddedStore;

fn open() -> (tempfile::TempDir, Arc<EmbeddedStore>) {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = EmbeddedStore::open(dir.path()).expect("open the embedded store");
    (dir, Arc::new(store))
}

fn open_in_memory() -> ((), Arc<EmbeddedStore>) {
    let store = EmbeddedStore::open_in_memory().expect("open the in-memory store");
    ((), Arc::new(store))
}

/// One `#[tokio::test]` per shared case, each on a fresh store, in one module
/// per way of opening the store.
macro_rules! shared_cases {
    ($open:path; $($module:ident :: $case:ident),* $(,)?) => {
        $(
            #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
            async fn $case() {
                let (_dir, store) = $open();
                $module::$case(store.as_ref()).await;
            }
        )*
    };
}

/// Every shared case, against the store `$open` returns.
macro_rules! all_shared_cases {
    ($open:path) => {
        shared_cases!($open;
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
            let (_dir, store) = $open();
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
            let (_dir, store) = $open();
            origin::plugin_writes_carry_their_origin(store).await;
        }
    };
}

mod on_disk {
    use super::*;
    all_shared_cases!(super::open);
}

mod in_memory {
    use super::*;
    all_shared_cases!(super::open_in_memory);
}

/// The embedded engine stores a top-level JSON null as such.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn json_null_round_trips() {
    let (_dir, store) = open();
    let got = crud::json_null_write(store.as_ref()).await;
    assert_eq!(
        got.expect("write"),
        ferropress_core::value::Value::Json(serde_json::Value::Null)
    );
}

/// The store starts its id counter at one past the highest id it holds when it opens.
/// An id deleted the plain way is therefore handed out again after a reopen; one deleted
/// with [`delete_retiring_id`](ferropress_core::id_fence::delete_retiring_id), along with
/// the ids its delete cascaded to, never is.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_retired_id_is_not_handed_out_after_a_reopen() {
    use ferropress_core::id_fence::delete_retiring_id;
    use ferropress_core::value::{FieldMap, TypeName, Value};
    use ferropress_core::{COMMENT_TYPE, POST_TYPE};

    let post = TypeName::from(POST_TYPE);
    let dir = tempfile::tempdir().expect("tempdir");
    let create_post = |store: Arc<EmbeddedStore>, slug: &'static str| async move {
        let mut f: FieldMap = std::collections::HashMap::new();
        f.insert("slug".to_owned(), Value::String(slug.to_owned()));
        store
            .create(&TypeName::from(POST_TYPE), f)
            .await
            .expect("create post")
    };

    let store = Arc::new(EmbeddedStore::open(dir.path()).expect("open"));
    create_post(Arc::clone(&store), "kept").await;
    let retired = create_post(Arc::clone(&store), "retired").await;
    // A comment on it is newer still, and goes with it (`@on_delete(cascade)`).
    let mut c: FieldMap = std::collections::HashMap::new();
    c.insert("post".to_owned(), Value::U64(retired.0));
    c.insert("body".to_owned(), Value::String("Nice.".to_owned()));
    let comment = store
        .create(&TypeName::from(COMMENT_TYPE), c)
        .await
        .expect("create comment");
    delete_retiring_id(store.as_ref(), &post, retired)
        .await
        .expect("retire");
    drop(store);

    let store = Arc::new(EmbeddedStore::open(dir.path()).expect("reopen"));
    let next = create_post(Arc::clone(&store), "next").await;
    assert!(
        next.0 > comment.0,
        "neither the post's id ({}) nor its comment's ({}) comes back: got {}",
        retired.0,
        comment.0,
        next.0
    );

    // The control: a plain delete of the newest object does hand its id out again, which
    // is the hazard the fence exists for.
    store.delete(&post, next).await.expect("plain delete");
    drop(store);
    let store = Arc::new(EmbeddedStore::open(dir.path()).expect("reopen"));
    let again = create_post(Arc::clone(&store), "again").await;
    assert_eq!(
        again, next,
        "a plain delete's id is reused after a reopen (if it no longer is, rhypedb#115/#116 \
         landed and the fence is redundant)"
    );
}

/// Semantic search on the embedded store is refused with `Unavailable` at once,
/// never a hang: a query that embedded its text in-process deadlocked inside
/// ort when no ONNX runtime was loadable (rhypedb#70), so the request never
/// answered.
///
/// The searches run in a child process (this test binary, re-run on
/// [`vector_search_refusal_child`]) that is killed at a deadline. A hung search
/// cannot be failed in-process: it pins a blocking thread that a runtime's drop
/// waits on, and the stuck ort thread also blocks the process's exit, so an
/// in-process deadline would turn the failure into a hang of the test binary.
#[test]
fn vector_search_is_refused_promptly() {
    let exe = std::env::current_exe().expect("this test binary's path");
    let mut child = Command::new(exe)
        .args([
            "vector_search_refusal_child",
            "--exact",
            "--ignored",
            "--nocapture",
            "--test-threads=1",
        ])
        .env(REFUSAL_CHILD_ENV, "1")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn the search child");
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        if child.try_wait().expect("poll the search child").is_some() {
            break;
        }
        if Instant::now() >= deadline {
            child.kill().expect("kill the hung search child");
            child.wait().expect("reap the search child");
            panic!("vector_search hung: the child did not answer within 30s");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let output = child.wait_with_output().expect("search child output");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success() && stdout.contains("1 passed"),
        "the search child failed ({}):\n{stdout}\n{}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
}

/// Set on the child [`vector_search_is_refused_promptly`] spawns.
const REFUSAL_CHILD_ENV: &str = "FERROPRESS_CONFORMANCE_REFUSAL_CHILD";

/// The child half of [`vector_search_is_refused_promptly`]: a create and update
/// of a vectorized type, then three searches, each refused with `Unavailable`
/// (repeated, so a refusal that leaves a stuck thread per call shows). The
/// writes make the pin cover an embed worker too: one that took embed jobs
/// would hang in ort and keep this child from exiting before its deadline. Ignored so a plain run skips it; run directly with
/// `--ignored` and without the env var it does nothing.
#[test]
#[ignore = "run in a child process by vector_search_is_refused_promptly"]
fn vector_search_refusal_child() {
    if std::env::var_os(REFUSAL_CHILD_ENV).is_none() {
        return;
    }
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .expect("runtime");
    runtime.block_on(async {
        let (_dir, store) = open();
        crud::create_get_update_round_trip(store.as_ref()).await;
        for _ in 0..3 {
            match store.vector_search(vector::query("fox", 3)).await {
                Err(CoreError::Unavailable(reason)) => {
                    assert!(reason.contains("semantic search is off"), "{reason}");
                }
                other => panic!("expected Unavailable, got {other:?}"),
            }
        }
    });
}

/// One process cannot open an embedded data dir twice, so the two racing
/// boots share one handle.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn concurrent_first_boots_seed_once() {
    let (_dir, store) = open();
    seed::concurrent_first_boots_seed_once(store.as_ref(), store.as_ref()).await;
}

/// Racing bootstrap-admin starts, sharing one handle as above, on disk and in
/// memory.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_starts_create_one_admin() {
    let (_dir, store) = open();
    bootstrap::concurrent_starts_create_one_admin(store.as_ref(), store.as_ref()).await;
    let ((), store) = open_in_memory();
    bootstrap::concurrent_starts_create_one_admin(store.as_ref(), store.as_ref()).await;
}

/// Racing bootstrap-admin starts configured with different usernames.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn differently_configured_starts_create_one_admin() {
    let (_dir, store) = open();
    bootstrap::differently_configured_starts_create_one_admin(store.as_ref(), store.as_ref()).await;
    let ((), store) = open_in_memory();
    bootstrap::differently_configured_starts_create_one_admin(store.as_ref(), store.as_ref()).await;
}

/// A start that claims after the admin's start released the claim sees the
/// admin and creates nothing. Takes an owned handle (it wraps the store), so
/// it is registered here rather than in the shared list.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn late_claimant_after_release_sees_the_admin() {
    let (_dir, store) = open();
    bootstrap::late_claimant_after_release_sees_the_admin(store).await;
    let ((), store) = open_in_memory();
    bootstrap::late_claimant_after_release_sees_the_admin(store).await;
}

/// Releasing the claim never deletes a row that has come to hold the claim's
/// old id (an owned handle: the case wraps the store).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn release_never_deletes_a_reused_claim_id() {
    let (_dir, store) = open();
    bootstrap::release_never_deletes_a_reused_claim_id(store).await;
    let ((), store) = open_in_memory();
    bootstrap::release_never_deletes_a_reused_claim_id(store).await;
}
