//! [`PluginHost::refuse_content_writes`]: a `write_store` plugin is refused with
//! an error naming it, and nothing else is affected.

use std::sync::Arc;

use ferropress_core::error::{CoreError, Result as CoreResult};
use ferropress_core::plugin_caps::ContentWriter;

use crate::{Capabilities, HostLimits, PluginHost};

/// The smallest valid wasm module (magic + version, no sections): enough for
/// extism to build a plugin with no imports.
const EMPTY_MODULE: &[u8] = b"\0asm\x01\0\0\0";

const REASON: &str = "the remote store cannot tag plugin writes (rhypedb#62)";

/// A writer that must never be reached.
struct UnreachableWriter;

impl ContentWriter for UnreachableWriter {
    fn create_page_stub(&self, _slug: &str, _title: &str) -> CoreResult<u64> {
        panic!("a refused host must never reach its writer")
    }

    fn set_meta(
        &self,
        _type_name: &str,
        _id: u64,
        _namespace: &str,
        _key: &str,
        _value: serde_json::Value,
    ) -> CoreResult<()> {
        panic!("a refused host must never reach its writer")
    }
}

fn writer_caps() -> Capabilities {
    Capabilities {
        write_store: true,
        ..Capabilities::default()
    }
}

#[test]
fn a_write_store_plugin_is_refused_by_name() {
    let mut host = PluginHost::new().refuse_content_writes(REASON);
    let err = host
        .load_plugin(
            "page-stubber",
            EMPTY_MODULE,
            writer_caps(),
            HostLimits::default(),
            None,
        )
        .expect_err("a write_store plugin must be refused");
    let CoreError::Validation(msg) = err else {
        panic!("expected a Validation error, got {err:?}");
    };
    assert!(msg.contains("`page-stubber`"), "names the plugin: {msg}");
    assert!(msg.contains("write_store"), "names the capability: {msg}");
    assert!(msg.contains(REASON), "carries the reason: {msg}");
    assert!(!host.has_plugin("page-stubber"));
}

#[test]
fn refusal_overrides_an_injected_writer() {
    let mut host = PluginHost::new()
        .with_content_writer(Arc::new(UnreachableWriter))
        .refuse_content_writes(REASON);
    assert!(
        host.load_plugin(
            "w",
            EMPTY_MODULE,
            writer_caps(),
            HostLimits::default(),
            None
        )
        .is_err()
    );
    assert!(!host.has_plugin("w"));
}

#[test]
fn refusal_leaves_other_plugins_loadable() {
    let mut host = PluginHost::new().refuse_content_writes(REASON);
    host.load_plugin(
        "pure",
        EMPTY_MODULE,
        Capabilities::default(),
        HostLimits::default(),
        None,
    )
    .expect("a plugin without write_store still loads");
    assert!(host.has_plugin("pure"));
}

#[test]
fn load_dir_skips_a_refused_plugin_and_loads_the_rest() {
    let dir = tempfile::tempdir().expect("tempdir");
    for (id, write) in [("writer", true), ("reader", false)] {
        let sub = dir.path().join(id);
        std::fs::create_dir(&sub).expect("mkdir");
        std::fs::write(sub.join("p.wasm"), EMPTY_MODULE).expect("wasm");
        std::fs::write(
            sub.join("plugin.toml"),
            format!("id = \"{id}\"\nwasm = \"p.wasm\"\n[capabilities]\nwrite_store = {write}\n"),
        )
        .expect("manifest");
    }
    let mut host = PluginHost::new().refuse_content_writes(REASON);
    host.load_dir(dir.path()).expect("the scan itself succeeds");
    assert!(
        !host.has_plugin("writer"),
        "the write_store plugin is refused"
    );
    assert!(host.has_plugin("reader"), "the other plugin still loads");
}
