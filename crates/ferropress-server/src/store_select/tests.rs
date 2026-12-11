//! Store selection: explicit backend choice and the remote store's options.
//! (The boot seed is proven end to end in `tests/fresh_install_e2e.rs`, and
//! its semantics on both adapters in `ferropress-store-conformance`.)

use std::path::PathBuf;

use ferropress_core::entity::plugin_setting_key;
use ferropress_core::value::{FieldMap, Object, ObjectId, TypeName, Value};
use ferropress_core::{PAGE_TYPE, SETTING_TYPE, Status};
use ferropress_plugin_host::{Capabilities, HostLimits};
use serde_json::json;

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

/// The probe plugin's id: the namespace of its settings and of its `meta` writes.
const PROBE: &str = "probe";

/// A plugin guest, in the WebAssembly text format, with one export per capability
/// host function: each hands the function its own input and answers what the host
/// answered. The input is copied into extism memory and the answer read out of it,
/// as an `extism-pdk` guest does, so a call goes through the host function, the
/// port behind it and the selected store, and back.
const PROBE_GUEST: &str = r#"
(module
  (import "extism:host/env" "input_length" (func $input_length (result i64)))
  (import "extism:host/env" "input_load_u8" (func $input_load_u8 (param i64) (result i32)))
  (import "extism:host/env" "alloc" (func $alloc (param i64) (result i64)))
  (import "extism:host/env" "store_u8" (func $store_u8 (param i64 i32)))
  (import "extism:host/env" "length" (func $length (param i64) (result i64)))
  (import "extism:host/env" "output_set" (func $output_set (param i64 i64)))
  (import "extism:host/user" "fp_lookup_slug" (func $fp_lookup_slug (param i64) (result i64)))
  (import "extism:host/user" "fp_create_page_stub" (func $fp_create_page_stub (param i64) (result i64)))
  (import "extism:host/user" "fp_set_meta" (func $fp_set_meta (param i64) (result i64)))
  (import "extism:host/user" "fp_get_setting" (func $fp_get_setting (param i64) (result i64)))

  ;; The call's input, copied into a new block of extism memory.
  (func $input (result i64) (local $n i64) (local $at i64) (local $i i64)
    (local.set $n (call $input_length))
    (local.set $at (call $alloc (local.get $n)))
    (block $copied
      (loop $copy
        (br_if $copied (i64.ge_u (local.get $i) (local.get $n)))
        (call $store_u8
          (i64.add (local.get $at) (local.get $i))
          (call $input_load_u8 (local.get $i)))
        (local.set $i (i64.add (local.get $i) (i64.const 1)))
        (br $copy)))
    (local.get $at))

  ;; Answer the block at `at`, whole.
  (func $answer (param $at i64) (result i32)
    (call $output_set (local.get $at) (call $length (local.get $at)))
    (i32.const 0))

  (func (export "lookup_slug") (result i32)
    (call $answer (call $fp_lookup_slug (call $input))))
  (func (export "create_page_stub") (result i32)
    (call $answer (call $fp_create_page_stub (call $input))))
  (func (export "set_meta") (result i32)
    (call $answer (call $fp_set_meta (call $input))))
  (func (export "get_setting") (result i32)
    (call $answer (call $fp_get_setting (call $input))))
)
"#;

/// Every capability a plugin can be granted.
fn every_capability() -> Capabilities {
    Capabilities {
        read_store: true,
        write_store: true,
        plugin_settings: true,
        ..Capabilities::default()
    }
}

/// Call the probe's `export` with `input` and parse its answer. Off the async
/// runtime: the capability ports are synchronous, and the remote store's block on
/// their own connection.
async fn probe(
    host: &Arc<PluginHost>,
    export: &'static str,
    input: serde_json::Value,
) -> serde_json::Value {
    let host = Arc::clone(host);
    // A string argument (a slug, a key) is passed bare; a request as its JSON.
    let input = match input {
        serde_json::Value::String(s) => s,
        other => other.to_string(),
    };
    let out = tokio::task::spawn_blocking(move || host.call(PROBE, export, input.as_bytes()))
        .await
        .expect("the plugin call ran")
        .unwrap_or_else(|e| panic!("calling the probe's {export}: {e}"));
    serde_json::from_slice(&out)
        .unwrap_or_else(|e| panic!("{export} answered {:?}: {e}", String::from_utf8_lossy(&out)))
}

/// A field of `obj`, which must be there.
fn field<'a>(obj: &'a Object, name: &str) -> &'a Value {
    obj.get(name)
        .unwrap_or_else(|| panic!("no {name} in {obj:?}"))
}

/// `with_plugin_capabilities` wires every capability port of the selected store
/// into the host: a plugin granted them calls each host function, what it writes
/// is in the selected store, and what is in the store is what it reads. A host
/// without the ports refuses the plugin (deny-by-default), so a port the wiring
/// left out, or one wired to anything but the selected store, fails this.
async fn assert_wires_every_capability(selected: &SelectedStore) {
    let guest = wat::parse_str(PROBE_GUEST).expect("the probe guest assembles");
    PluginHost::new()
        .load_plugin(
            PROBE,
            &guest,
            every_capability(),
            HostLimits::default(),
            None,
        )
        .expect_err("a host without the ports must refuse the plugin");
    let mut host = with_plugin_capabilities(PluginHost::new(), selected);
    if let Err(e) = host.load_plugin(
        PROBE,
        &guest,
        every_capability(),
        HostLimits::default(),
        None,
    ) {
        panic!("the selected store's capability ports are not all wired: {e}");
    }
    let host = Arc::new(host);
    let store = &selected.store;
    let page_type = TypeName::from(PAGE_TYPE);

    // content:write: a stub page, made in the selected store.
    let made = probe(
        &host,
        "create_page_stub",
        json!({ "slug": "probe-stub", "title": "Probe stub" }),
    )
    .await;
    let id = made["id"]
        .as_u64()
        .unwrap_or_else(|| panic!("create_page_stub answered {made}"));
    let page = store
        .get(&page_type, ObjectId(id))
        .await
        .expect("the stub page");
    assert_eq!(
        field(&page, "slug"),
        &Value::String("probe-stub".to_owned())
    );
    assert_eq!(
        field(&page, "title"),
        &Value::String("Probe stub".to_owned())
    );
    assert_eq!(
        field(&page, "status"),
        &Value::String(Status::Draft.as_str().to_owned())
    );

    // content:write: a meta key, under the plugin's own namespace.
    let set = probe(
        &host,
        "set_meta",
        json!({ "type": PAGE_TYPE, "id": id, "key": "seen", "value": 7 }),
    )
    .await;
    assert_eq!(set, json!(true));
    let page = store
        .get(&page_type, ObjectId(id))
        .await
        .expect("the stub page");
    assert_eq!(
        field(&page, "meta"),
        &Value::Json(json!({ PROBE: { "seen": 7 } }))
    );

    // content:read: a draft answers no slug; once published in the store, it does.
    assert_eq!(
        probe(&host, "lookup_slug", json!("probe-stub")).await,
        json!(null)
    );
    let mut published = FieldMap::new();
    published.insert(
        "status".to_owned(),
        Value::String(Status::Published.as_str().to_owned()),
    );
    store
        .update(&page_type, ObjectId(id), published)
        .await
        .expect("publish the stub");
    assert_eq!(
        probe(&host, "lookup_slug", json!("probe-stub")).await,
        json!({ "id": id, "type": PAGE_TYPE, "title": "Probe stub", "slug": "probe-stub" })
    );

    // plugin_settings: unset, then the value saved in the store.
    assert_eq!(
        probe(&host, "get_setting", json!("greeting")).await,
        json!(null)
    );
    let mut setting = FieldMap::new();
    setting.insert(
        "key".to_owned(),
        Value::String(plugin_setting_key(PROBE, "greeting")),
    );
    setting.insert("value".to_owned(), Value::String(r#""hello""#.to_owned()));
    setting.insert("autoload".to_owned(), Value::Bool(false));
    store
        .create(&TypeName::from(SETTING_TYPE), setting)
        .await
        .expect("save the setting");
    assert_eq!(
        probe(&host, "get_setting", json!("greeting")).await,
        json!("hello")
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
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
    assert_wires_every_capability(&selected).await;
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
    assert_wires_every_capability(&selected).await;
}
