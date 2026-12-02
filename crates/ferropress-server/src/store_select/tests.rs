//! Store selection: explicit backend choice, the idempotent boot seed, and
//! the remote store's options.

use std::path::PathBuf;

use ferropress_core::TAXONOMY_TYPE;
use ferropress_core::seed::DEFAULT_TAXONOMIES;
use ferropress_core::value::{TypeName, Value};

use super::*;
use crate::config::StoreBackend;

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
