//! Store selection: explicit backend choice and the remote store's options.
//! (The boot seed is proven end to end in `tests/fresh_install_e2e.rs`, and
//! its semantics on both adapters in `ferropress-store-conformance`.)

use std::path::PathBuf;

use super::*;
use crate::config::StoreBackend;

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
