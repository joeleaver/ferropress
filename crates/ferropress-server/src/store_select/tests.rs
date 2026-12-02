//! Store selection: the boot seed is idempotent, and the remote store's plugin
//! policy refuses `content:write` plugins by name.

use std::path::PathBuf;

use ferropress_core::TAXONOMY_TYPE;
use ferropress_core::seed::DEFAULT_TAXONOMIES;
use ferropress_core::value::{TypeName, Value};
use ferropress_plugin_host::{Capabilities, HostLimits, PluginHost};

use super::*;
use crate::config::StoreBackend;

/// The smallest valid wasm module: enough for extism to build a plugin.
const EMPTY_MODULE: &[u8] = b"\0asm\x01\0\0\0";

fn embedded_args(dir: PathBuf) -> StoreArgs {
    StoreArgs {
        backend: StoreBackend::Embedded,
        data_dir: dir,
        rhypedb_addr: None,
        rhypedb_http: None,
        rhypedb_feed_canary_secs: 60,
    }
}

#[tokio::test]
async fn seeding_on_every_start_leaves_one_copy_of_each_default() {
    let dir = tempfile::tempdir().expect("tempdir");
    let selected = select_store(&embedded_args(dir.path().to_path_buf()))
        .await
        .expect("open");
    seed_on_start(selected.store.as_ref())
        .await
        .expect("first start");
    seed_on_start(selected.store.as_ref())
        .await
        .expect("second start");

    let rows = selected
        .store
        .scan(&TypeName::from(TAXONOMY_TYPE))
        .await
        .expect("scan");
    let mut keys: Vec<String> = rows
        .iter()
        .filter_map(|o| match o.get("key") {
            Some(Value::String(k)) => Some(k.clone()),
            _ => None,
        })
        .collect();
    keys.sort();
    let mut want: Vec<String> = DEFAULT_TAXONOMIES
        .iter()
        .map(|(k, _, _)| (*k).to_owned())
        .collect();
    want.sort();
    assert_eq!(keys, want, "exactly one row per default taxonomy");
}

#[tokio::test]
async fn a_half_configured_remote_is_a_startup_error() {
    let args = StoreArgs {
        backend: StoreBackend::Remote,
        data_dir: PathBuf::from("./unused"),
        rhypedb_addr: Some("127.0.0.1:1".to_owned()),
        rhypedb_http: None,
        rhypedb_feed_canary_secs: 60,
    };
    let Err(err) = select_store(&args).await else {
        panic!("a remote store without --rhypedb-http must not open");
    };
    assert!(format!("{err:#}").contains("--rhypedb-http"), "{err:#}");
}

#[tokio::test]
async fn the_embedded_store_wires_content_write() {
    let dir = tempfile::tempdir().expect("tempdir");
    let selected = select_store(&embedded_args(dir.path().to_path_buf()))
        .await
        .expect("open");
    assert_eq!(selected.plugin_write_refusal, None);
}

/// The remote policy, applied through the same wiring `run_server` uses,
/// refuses a `write_store` plugin with an error naming it, and still loads a
/// plugin without that grant.
#[tokio::test]
async fn the_remote_policy_refuses_content_write_plugins_by_name() {
    let dir = tempfile::tempdir().expect("tempdir");
    // The ports come from an embedded store; only the policy is the remote one
    // (a live server is the conformance suite's job, not this unit test's).
    let mut selected = select_store(&embedded_args(dir.path().to_path_buf()))
        .await
        .expect("open");
    selected.plugin_write_refusal = Some(REMOTE_PLUGIN_WRITE_REFUSAL);
    let mut host = with_plugin_capabilities(PluginHost::new(), &selected);

    let caps = Capabilities {
        write_store: true,
        ..Capabilities::default()
    };
    let err = host
        .load_plugin("stubber", EMPTY_MODULE, caps, HostLimits::default(), None)
        .expect_err("refused");
    let msg = err.to_string();
    assert!(msg.contains("`stubber`"), "{msg}");
    assert!(msg.contains("rhypedb#62"), "{msg}");

    host.load_plugin(
        "pure",
        EMPTY_MODULE,
        Capabilities::default(),
        HostLimits::default(),
        None,
    )
    .expect("a plugin without write_store loads");
}

#[test]
fn a_slow_canary_keeps_its_rows_from_being_swept() {
    let fast = remote_options(Duration::from_secs(60));
    assert_eq!(fast.canary_interval, Duration::from_secs(60));
    assert_eq!(
        fast.canary_stale_after,
        RemoteOptions::default().canary_stale_after
    );
    let slow = remote_options(Duration::from_secs(300));
    assert_eq!(slow.canary_stale_after, Duration::from_secs(3000));
}
