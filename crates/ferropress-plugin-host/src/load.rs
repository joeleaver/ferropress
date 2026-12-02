//! Building one plugin: the extism manifest (limits, allowed hosts) and the
//! deny-by-default builder that wires host functions only for granted, backed
//! capabilities.

use std::sync::{Arc, Mutex};

use extism::{Manifest, PluginBuilder, UserData, ValType, Wasm};

use ferropress_core::error::{CoreError, Result as CoreResult};
use ferropress_render_form::FormSchema;

use crate::host_fns::{
    SettingsBackend, WriteBackend, fp_create_page_stub, fp_get_setting, fp_lookup_slug, fp_set_meta,
};
use crate::{Capabilities, ContentWrites, HostLimits, PluginHost};

impl PluginHost {
    /// Load a plugin module under `id` with the given capabilities + limits.
    /// Builds an extism [`Manifest`] (timeout + memory ceiling + `allowed_hosts`)
    /// and a deny-by-default [`PluginBuilder`] (`with_wasi(false)`, host functions
    /// added only for granted capabilities).
    pub fn load_plugin(
        &mut self,
        id: &str,
        wasm_bytes: &[u8],
        capabilities: Capabilities,
        limits: HostLimits,
        settings: Option<&FormSchema>,
    ) -> CoreResult<()> {
        // The plugin id is the `Setting`-key namespace root (`plugin.{id}.…`) and a
        // meta sub-object key, so it must be well-formed — no `.`, which would make
        // the `plugin.{id}.{bare}` join ambiguous between a dotted-prefix id pair and
        // let a plugin read across namespaces. Reject a bad id at load (deny-by-default).
        if !ferropress_core::entity::is_valid_plugin_id(id) {
            return Err(CoreError::Validation(format!(
                "invalid plugin id {id:?} (allowed: ASCII alphanumeric, '-', '_'; no '.')"
            )));
        }

        // A refused `content:write` fails the load outright, naming the plugin,
        // before any wasm is compiled.
        if capabilities.write_store
            && let ContentWrites::Refused(reason) = &self.writes
        {
            return Err(CoreError::Validation(format!(
                "plugin `{id}` is granted content:write (`write_store`), which this server \
                 refuses: {reason}"
            )));
        }

        let mut manifest =
            Manifest::new([Wasm::data(wasm_bytes.to_vec())]).with_timeout(limits.timeout);
        if let Some(pages) = limits.max_memory_pages {
            manifest = manifest.with_memory_max(pages);
        }
        if capabilities.http_fetch {
            for host in &capabilities.allowed_hosts {
                manifest = manifest.with_allowed_host(host);
            }
        }

        // Deny-by-default: WASI off; host functions are added ONLY for granted
        // capabilities. An ungranted capability has NO import in the guest, so a
        // plugin can never call a host function it did not declare.
        let mut builder = PluginBuilder::new(manifest).with_wasi(false);

        // `content:read` (`read_store`): expose `fp_lookup_slug`, backed by the
        // injected `ContentReader`. If a plugin declares `read_store` but no backend
        // was wired, the host function is absent and the plugin fails to
        // instantiate — surfaced clearly rather than silently granting nothing.
        if capabilities.read_store {
            match &self.content {
                Some(content) => {
                    builder = builder.with_function(
                        "fp_lookup_slug",
                        [ValType::I64],
                        [ValType::I64],
                        UserData::new(Arc::clone(content)),
                        fp_lookup_slug,
                    );
                }
                None => {
                    tracing::warn!(
                        plugin = id,
                        "plugin requests `read_store` but no ContentReader is wired; \
                         `fp_lookup_slug` will be unresolved and the plugin will fail to load"
                    );
                }
            }
        }

        // `content:write` (`write_store`): expose `fp_create_page_stub` + `fp_set_meta`,
        // backed by the injected `ContentWriter`. Same deny-by-default posture as
        // read_store: if the backend is unwired, the host functions are absent and a
        // `write_store` plugin fails to instantiate (rather than silently granting
        // nothing). Production wires the writer where the feed-loop guard holds
        // (plugin writes carry PLUGIN_ORIGIN; the action bridge excludes it); a
        // refused writer was rejected above.
        if capabilities.write_store {
            match &self.writes {
                ContentWrites::Wired(writer) => {
                    builder = builder.with_function(
                        "fp_create_page_stub",
                        [ValType::I64],
                        [ValType::I64],
                        UserData::new(WriteBackend {
                            writer: Arc::clone(writer),
                            plugin_id: id.to_owned(),
                        }),
                        fp_create_page_stub,
                    );
                    builder = builder.with_function(
                        "fp_set_meta",
                        [ValType::I64],
                        [ValType::I64],
                        UserData::new(WriteBackend {
                            writer: Arc::clone(writer),
                            plugin_id: id.to_owned(),
                        }),
                        fp_set_meta,
                    );
                }
                ContentWrites::Unwired | ContentWrites::Refused(_) => {
                    tracing::warn!(
                        plugin = id,
                        "plugin requests `write_store` but no ContentWriter is wired; \
                         write host functions will be unresolved and the plugin will fail to load"
                    );
                }
            }
        }

        // `plugin_settings`: expose `fp_get_setting`, backed by the injected
        // `PluginSettingsReader`. The UserData carries the CALLING plugin's id as the
        // namespace (so a plugin can only ever read its OWN config — cross-plugin/core
        // reads are structurally impossible) plus this plugin's schema defaults, which
        // the host overlays when a value is unset (the guest sees the effective value
        // without re-embedding its defaults). Same deny-by-default posture: an
        // un-backed `plugin_settings` grant leaves the host function unresolved and the
        // plugin fails to instantiate.
        if capabilities.plugin_settings {
            match &self.settings_reader {
                Some(reader) => {
                    let defaults = settings.map(FormSchema::defaults).unwrap_or_default();
                    builder = builder.with_function(
                        "fp_get_setting",
                        [ValType::I64],
                        [ValType::I64],
                        UserData::new(SettingsBackend {
                            reader: Arc::clone(reader),
                            plugin_id: id.to_owned(),
                            defaults: Arc::new(defaults),
                        }),
                        fp_get_setting,
                    );
                }
                None => {
                    tracing::warn!(
                        plugin = id,
                        "plugin requests `plugin_settings` but no PluginSettingsReader is wired; \
                         `fp_get_setting` will be unresolved and the plugin will fail to load"
                    );
                }
            }
        }

        let plugin = builder
            .build()
            .map_err(|e| CoreError::Unavailable(format!("building plugin {id}: {e}")))?;

        self.plugins.insert(id.to_owned(), Mutex::new(plugin));
        Ok(())
    }
}
