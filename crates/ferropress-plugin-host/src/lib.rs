//! # ferropress-plugin-host
//!
//! Ferropress's embedded WASM plugin runtime, built on the **`extism`** host SDK.
//! Ferropress owns the resource limits and the capability surface; a plugin is a
//! sandboxed WebAssembly module with the Extism bytes-in / bytes-out ABI (so the
//! 11-language Extism PDK authors them).
//!
//! Three load-bearing mechanisms, all configured by the host — never the guest:
//!
//! 1. **Resource limits** ([`HostLimits`]) — a wall-clock `timeout` and a
//!    linear-memory page ceiling, applied to every plugin's extism [`Manifest`].
//! 2. **Capabilities are deny-by-default** ([`Capabilities`]). A plugin gets NO
//!    host access unless granted: no WASI, no network (`allowed_hosts` empty), and
//!    only the host functions a granted capability wires in. An empty capability
//!    set is a pure-compute plugin.
//! 3. **Hook bus** ([`HookBus`]) — a WordPress-style action/filter dispatcher.
//!    Actions observe an event; filters transform its JSON payload.
//!
//! The host also implements [`ferropress_render::CustomBlockRenderer`], so the one
//! shared render crate can resolve `BlockKind::Custom` blocks by calling a
//! plugin's `render_block` export — without taking any wasmtime/extism dependency
//! itself.
//!
//! `extism` is the runtime, but [`PluginHost`] is the seam: the public API here
//! (load / call / dispatch + [`Capabilities`]/[`HostLimits`]) is runtime-agnostic,
//! so the implementation could move to raw wasmtime later without touching callers.

mod caps;
mod hook_bus;
mod host_fns;
mod load;
mod manifest;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use extism::Plugin;

use ferropress_core::error::{CoreError, Result as CoreResult};
use ferropress_core::hook::{HookDispatcher, HookEvent, HookKind};
use ferropress_core::plugin_caps::{ContentReader, ContentWriter, PluginSettingsReader};
use ferropress_render::{CustomBlockRenderer, Html};
use ferropress_render_form::{FormSchema, PluginCatalog, PluginDescriptor};

pub use caps::{Capabilities, HostLimits};
pub use hook_bus::{HookBus, HookRegistration};

// The settings-schema parser is unit-tested from `tests`, against the crate root.
#[cfg(test)]
use manifest::parse_settings_schema;

/// The guest export a plugin must provide to render a custom block: it receives
/// JSON `{ "name": <block name>, "data": <block payload> }` and returns HTML bytes.
const BLOCK_RENDER_EXPORT: &str = "render_block";

// ---------------------------------------------------------------------------
// The host
// ---------------------------------------------------------------------------

/// How the host answers a plugin's `write_store` grant.
enum ContentWrites {
    /// No backend: the write host functions are not wired (the plugin fails to
    /// instantiate on the unresolved imports).
    Unwired,
    /// Writes go to this backend.
    Wired(Arc<dyn ContentWriter>),
    /// Loading a `write_store` plugin is refused, for this reason.
    Refused(String),
}

/// The plugin host. Owns the loaded plugins and the [`HookBus`]. One per server,
/// shared as `Arc<PluginHost>`.
///
/// Each [`Plugin`] is single-threaded, so it is held behind a `Mutex` — calls to
/// one plugin serialize, which is exactly extism's requirement, while different
/// plugins run independently.
pub struct PluginHost {
    plugins: HashMap<String, Mutex<Plugin>>,
    bus: HookBus,
    /// Manifest-level metadata for each loaded plugin (display name + parsed config
    /// schema), keyed by plugin id. Backs the [`PluginCatalog`] port the admin uses
    /// to list plugins and fetch a plugin's settings schema. Populated by
    /// [`load_manifest`](Self::load_manifest); a plugin loaded via the lower-level
    /// [`load_plugin`](Self::load_plugin) (e.g. in tests) is runnable but not listed.
    catalog: HashMap<String, CatalogEntry>,
    /// The `content:read` capability backend. `None` until injected via
    /// [`with_content_reader`](Self::with_content_reader); when absent, a plugin's
    /// `read_store` grant has no effect (the `fp_lookup_slug` host function is not
    /// wired, so deny-by-default holds).
    content: Option<Arc<dyn ContentReader>>,
    /// The `content:write` capability backend: unwired until injected via
    /// [`with_content_writer`](Self::with_content_writer) (a `write_store` grant
    /// then has no host functions, so deny-by-default holds), or refused outright
    /// via [`refuse_content_writes`](Self::refuse_content_writes). Production
    /// wires it on the embedded store, where the feed-loop guard holds (plugin
    /// writes carry `PLUGIN_ORIGIN` and the action-hook bridge excludes it), and
    /// refuses it where that guard cannot hold.
    writes: ContentWrites,
    /// The `plugin_settings` capability backend. `None` until injected via
    /// [`with_plugin_settings`](Self::with_plugin_settings); when absent, a plugin's
    /// `plugin_settings` grant has no effect (the `fp_get_setting` host function is
    /// not wired, so deny-by-default holds).
    settings_reader: Option<Arc<dyn PluginSettingsReader>>,
}

/// Manifest-derived metadata for a loaded plugin (the [`PluginCatalog`] payload).
struct CatalogEntry {
    /// Display name (manifest `name`, falling back to the id).
    name: String,
    /// The parsed config form, if the plugin ships one. Held with BARE field keys —
    /// the host owns the persisted `plugin.<id>.` key prefix.
    schema: Option<FormSchema>,
}

impl PluginHost {
    /// An empty host (no plugins, no capability backends). Plugins are added via
    /// [`load_plugin`] / [`load_dir`]; capability backends via the `with_*` setters.
    pub fn new() -> Self {
        Self {
            plugins: HashMap::new(),
            bus: HookBus::new(),
            catalog: HashMap::new(),
            content: None,
            writes: ContentWrites::Unwired,
            settings_reader: None,
        }
    }

    /// Inject the `content:read` capability backend (the embedded store's
    /// synchronous [`ContentReader`]). Plugins granted `read_store` then get the
    /// `fp_lookup_slug` host function backed by it. MUST be set before
    /// [`load_dir`](Self::load_dir) / [`load_plugin`](Self::load_plugin), since the
    /// host function is wired at plugin-build time.
    pub fn with_content_reader(mut self, content: Arc<dyn ContentReader>) -> Self {
        self.content = Some(content);
        self
    }

    /// Inject the `content:write` capability backend (the embedded store's
    /// synchronous [`ContentWriter`]). Plugins granted `write_store` then get the
    /// `fp_create_page_stub` / `fp_set_meta` host functions backed by it. MUST be
    /// set before [`load_dir`](Self::load_dir) / [`load_plugin`](Self::load_plugin).
    ///
    /// A write from a plugin commits and emits a `ChangeEvent`, which the
    /// action-hook bridge would otherwise re-dispatch — a `write→change→action→write`
    /// loop. That loop is broken by the write-origin guard: the `ContentWriter`
    /// backend stamps every plugin write with
    /// [`PLUGIN_ORIGIN`](ferropress_core::plugin_caps::PLUGIN_ORIGIN) and the bridge
    /// subscribes with `exclude_origin = PLUGIN_ORIGIN`, so a plugin's own writes are
    /// filtered off the hub before they reach an action. It is therefore safe to wire
    /// this in production alongside the bridge (the composition root does).
    pub fn with_content_writer(mut self, writer: Arc<dyn ContentWriter>) -> Self {
        self.writes = ContentWrites::Wired(writer);
        self
    }

    /// Refuse the `content:write` capability: loading any plugin granted
    /// `write_store` then FAILS with an error naming the plugin and `reason`,
    /// instead of loading it with unresolved host functions. For a deployment
    /// whose store cannot uphold the feed-loop guard (see
    /// [`with_content_writer`](Self::with_content_writer)), e.g. a remote store
    /// whose protocol carries no write origin. Replaces any injected writer.
    pub fn refuse_content_writes(mut self, reason: impl Into<String>) -> Self {
        self.writes = ContentWrites::Refused(reason.into());
        self
    }

    /// Inject the `plugin_settings` capability backend (the embedded store's
    /// synchronous [`PluginSettingsReader`]). Plugins granted `plugin_settings` then
    /// get the `fp_get_setting` host function backed by it — reading their OWN config
    /// (the host passes the calling plugin's id as the namespace; the stored value is
    /// overlaid on the plugin's schema default). MUST be set before
    /// [`load_dir`](Self::load_dir) / [`load_plugin`](Self::load_plugin), since the
    /// host function is wired at plugin-build time. When absent, a plugin's
    /// `plugin_settings` grant leaves the host function unresolved and the plugin
    /// fails to instantiate (deny-by-default is structural).
    pub fn with_plugin_settings(mut self, reader: Arc<dyn PluginSettingsReader>) -> Self {
        self.settings_reader = Some(reader);
        self
    }

    /// Invoke one plugin export (Extism bytes-in/bytes-out) under its limits.
    /// Synchronous (an extism call is CPU-bound); async callers should
    /// `spawn_blocking`.
    pub fn call(&self, plugin_id: &str, export: &str, input: &[u8]) -> CoreResult<Vec<u8>> {
        let plugin = self
            .plugins
            .get(plugin_id)
            .ok_or_else(|| CoreError::Unavailable(format!("plugin {plugin_id} is not loaded")))?;
        let mut guard = plugin
            .lock()
            .map_err(|_| CoreError::Store(format!("plugin {plugin_id} mutex poisoned")))?;
        guard
            .call::<&[u8], Vec<u8>>(export, input)
            .map_err(|e| CoreError::Store(format!("plugin {plugin_id}.{export} failed: {e}")))
    }

    /// Whether a plugin id is loaded.
    pub fn has_plugin(&self, plugin_id: &str) -> bool {
        self.plugins.contains_key(plugin_id)
    }

    /// Dispatch a hook event to every registered plugin, in priority order.
    /// **Filter** hooks replace the payload with the guest's returned JSON (fed to
    /// the next filter and finally returned); **Action** hooks ignore the return.
    /// A failing hook is logged and skipped — one bad plugin never breaks the
    /// request. Synchronous; async callers should `spawn_blocking`.
    pub fn dispatch(&self, mut event: HookEvent) -> CoreResult<HookEvent> {
        let regs = self.bus.for_hook(&event.name);
        if regs.is_empty() {
            return Ok(event);
        }
        let input = serde_json::to_vec(&event.payload)
            .map_err(|e| CoreError::Store(format!("serializing hook payload: {e}")))?;
        // The payload may be transformed by filters; track the current bytes.
        let mut current = input;
        for reg in regs {
            match self.call(&reg.plugin_id, &reg.export, &current) {
                Ok(out) => {
                    if reg.kind == HookKind::Filter {
                        match serde_json::from_slice::<serde_json::Value>(&out) {
                            Ok(value) => {
                                event.payload = value;
                                current = out;
                            }
                            Err(e) => tracing::error!(
                                hook = %event.name,
                                plugin = %reg.plugin_id,
                                error = %e,
                                "filter returned invalid JSON; ignoring its output",
                            ),
                        }
                    }
                }
                Err(e) => tracing::error!(
                    hook = %event.name,
                    plugin = %reg.plugin_id,
                    error = %e,
                    "hook plugin failed; skipping",
                ),
            }
        }
        Ok(event)
    }

    /// Whether any plugin registered a hook under `name` (so a caller can skip
    /// [`dispatch`](Self::dispatch) — and the thread hop async callers need for
    /// it — when nothing listens).
    pub fn has_hooks(&self, name: &str) -> bool {
        self.bus.has_registrations(name)
    }

    /// Borrow the hook bus (register/unregister outside of manifest loading).
    pub fn bus_mut(&mut self) -> &mut HookBus {
        &mut self.bus
    }
}

/// The plugin host is the [`HookDispatcher`] port (declared in `ferropress-core`
/// so handlers can dispatch through `Arc<dyn HookDispatcher>` without depending on
/// extism). Both methods forward to the inherent ones above: in method-call
/// syntax an inherent method shadows a same-named trait method, so `self.dispatch`
/// / `self.has_hooks` resolve to `PluginHost`'s own — this delegates, it does not
/// recurse.
impl HookDispatcher for PluginHost {
    fn dispatch(&self, event: HookEvent) -> CoreResult<HookEvent> {
        self.dispatch(event)
    }

    fn has_hooks(&self, name: &str) -> bool {
        self.has_hooks(name)
    }
}

/// The plugin host is the [`PluginCatalog`] port (declared in `ferropress-render-form`
/// so the admin HTTP layer can list plugins + fetch a plugin's config schema without
/// depending on extism). Reads the manifest metadata recorded at load time.
impl PluginCatalog for PluginHost {
    fn plugins(&self) -> Vec<PluginDescriptor> {
        self.catalog
            .iter()
            .map(|(id, entry)| PluginDescriptor {
                id: id.clone(),
                name: entry.name.clone(),
                has_settings: entry.schema.is_some(),
            })
            .collect()
    }

    fn settings_schema(&self, id: &str) -> Option<FormSchema> {
        self.catalog.get(id).and_then(|e| e.schema.clone())
    }
}

impl Default for PluginHost {
    fn default() -> Self {
        Self::new()
    }
}

/// Resolve `BlockKind::Custom` blocks by calling the owning plugin's
/// `render_block` export. An absent plugin or a failing call yields `None`, so the
/// renderer falls back to its placeholder rather than erroring the whole page.
impl CustomBlockRenderer for PluginHost {
    fn render(&self, plugin: &str, name: &str, data: &serde_json::Value) -> Option<Html> {
        if !self.has_plugin(plugin) {
            return None;
        }
        let input = serde_json::to_vec(&serde_json::json!({ "name": name, "data": data }))
            .map_err(|e| tracing::error!(plugin, name, error = %e, "serializing block input"))
            .ok()?;
        match self.call(plugin, BLOCK_RENDER_EXPORT, &input) {
            Ok(bytes) => match String::from_utf8(bytes) {
                Ok(html) => Some(Html(html)),
                Err(e) => {
                    tracing::error!(plugin, name, error = %e, "custom block output was not UTF-8");
                    None
                }
            },
            Err(e) => {
                tracing::error!(plugin, name, error = %e, "custom block render failed");
                None
            }
        }
    }
}

// PluginHost is shared as `Arc<PluginHost>` across async tasks (it implements
// CustomBlockRenderer and is dispatched to from request handlers), so it must stay
// Send + Sync. `Mutex<Plugin>` provides that as long as extism's `Plugin: Send` —
// this assertion fails to compile if that ever stops holding (then switch to
// extism's `Pool`).
const _: fn() = || {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<PluginHost>();
};

#[cfg(test)]
mod tests;

#[cfg(test)]
mod write_refusal_tests;
