//! Store selection: explicit backend choice and the remote store's options.
//! (The boot seed is proven end to end in `tests/fresh_install_e2e.rs`, and
//! its semantics on both adapters in `ferropress-store-conformance`.)

use std::path::PathBuf;

use ferropress_plugin_host::{Capabilities, HostLimits};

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

/// Append `n` as unsigned LEB128, the wasm binary format's integer encoding.
fn leb128(out: &mut Vec<u8>, mut n: usize) {
    loop {
        let byte = (n & 0x7f) as u8;
        n >>= 7;
        if n == 0 {
            out.push(byte);
            return;
        }
        out.push(byte | 0x80);
    }
}

/// A wasm module whose only content is imports of the plugin host functions
/// `names`, each `(i64) -> i64` from extism's `extism:host/user` namespace, as
/// the host registers them. It instantiates only where every one is wired.
fn importing(names: &[&str]) -> Vec<u8> {
    let mut module = b"\0asm\x01\0\0\0".to_vec();
    // The type section: one type, `(func (param i64) (result i64))`.
    module.extend([0x01, 0x06, 0x01, 0x60, 0x01, 0x7e, 0x01, 0x7e]);
    let mut imports = Vec::new();
    leb128(&mut imports, names.len());
    for name in names {
        for part in ["extism:host/user", name] {
            leb128(&mut imports, part.len());
            imports.extend(part.as_bytes());
        }
        // A function import of type 0.
        imports.extend([0x00, 0x00]);
    }
    module.push(0x02);
    leb128(&mut module, imports.len());
    module.extend(imports);
    module
}

/// Each capability grant and the host functions it gives a plugin.
fn capability_imports() -> [(&'static str, Capabilities, &'static [&'static str]); 3] {
    [
        (
            "content-read",
            Capabilities {
                read_store: true,
                ..Capabilities::default()
            },
            &["fp_lookup_slug"],
        ),
        (
            "content-write",
            Capabilities {
                write_store: true,
                ..Capabilities::default()
            },
            &["fp_create_page_stub", "fp_set_meta"],
        ),
        (
            "plugin-settings",
            Capabilities {
                plugin_settings: true,
                ..Capabilities::default()
            },
            &["fp_get_setting"],
        ),
    ]
}

/// `with_plugin_capabilities` gives a host every capability port the selected
/// store backs: a plugin importing each port's host functions loads. A host
/// without the ports refuses the same plugin (deny-by-default), so a port the
/// wiring left out fails this.
fn assert_wires_every_capability(selected: &SelectedStore) {
    let mut wired = with_plugin_capabilities(PluginHost::new(), selected);
    for (capability, caps, imports) in capability_imports() {
        let module = importing(imports);
        PluginHost::new()
            .load_plugin(
                capability,
                &module,
                caps.clone(),
                HostLimits::default(),
                None,
            )
            .expect_err("a host without the port must refuse the plugin");
        if let Err(e) = wired.load_plugin(capability, &module, caps, HostLimits::default(), None) {
            panic!("the selected store's {capability} port is not wired: {e}");
        }
    }
}

#[tokio::test]
async fn the_embedded_store_wires_every_capability() {
    let dir = tempfile::tempdir().expect("tempdir");
    let args = StoreArgs {
        backend: StoreBackend::Embedded,
        data_dir: dir.path().join("db"),
        rhypedb_addr: None,
        rhypedb_http: None,
        rhypedb_feed_canary_secs: 30,
        rhypedb_feed_canary_timeout_secs: 10,
    };
    let selected = select_store(&args).await.expect("open the embedded store");
    assert_wires_every_capability(&selected);
}

/// The remote store, selected the way `run_server` selects it, against a real
/// `rhypedb-server` (CI's remote-conformance job enables the feature).
#[cfg(feature = "remote-store-tests")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_remote_store_wires_every_capability() {
    let server = ferropress_store_conformance::server::RhypedbServer::start();
    let args = StoreArgs {
        backend: StoreBackend::Remote,
        data_dir: PathBuf::from("./unused"),
        rhypedb_addr: Some(server.tcp_addr()),
        rhypedb_http: Some(server.http_base()),
        rhypedb_feed_canary_secs: 30,
        rhypedb_feed_canary_timeout_secs: 10,
    };
    let selected = select_store(&args).await.expect("connect the remote store");
    assert_wires_every_capability(&selected);
}
