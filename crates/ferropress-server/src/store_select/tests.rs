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
        rhypedb_feed_canary_secs: 30,
        rhypedb_feed_canary_timeout_secs: 10,
    };
    let Err(err) = select_store(&args).await else {
        panic!("a remote store without --rhypedb-http must not open");
    };
    assert!(format!("{err:#}").contains("--rhypedb-http"), "{err:#}");
}

#[test]
fn a_slow_canary_keeps_its_rows_from_being_swept() {
    let default = remote_options(Duration::from_secs(30), Duration::from_secs(10));
    assert_eq!(default.canary_interval, Duration::from_secs(30));
    assert_eq!(default.canary_timeout, Duration::from_secs(10));
    assert_eq!(
        default.canary_stale_after,
        RemoteOptions::default().canary_stale_after
    );
    let slow = remote_options(Duration::from_secs(300), Duration::from_secs(10));
    assert_eq!(slow.canary_stale_after, Duration::from_secs(3100));
    // A long timeout widens the window as well: a round lasts interval + timeout.
    let patient = remote_options(Duration::from_secs(30), Duration::from_secs(90));
    assert_eq!(patient.canary_stale_after, Duration::from_secs(1200));
}
