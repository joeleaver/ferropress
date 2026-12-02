//! The host-owned resource limits and the deny-by-default capability set a
//! plugin is loaded under.

use std::time::Duration;

#[cfg(doc)]
use extism::Manifest;

#[cfg(doc)]
use crate::PluginHost;

/// Per-plugin resource ceilings the host enforces (mapped onto extism's
/// [`Manifest`]). Not negotiable by the guest.
#[derive(Debug, Clone)]
pub struct HostLimits {
    /// Wall-clock budget for a single guest call; extism interrupts the plugin if
    /// it meets or exceeds this (`Manifest::with_timeout`).
    pub timeout: Duration,
    /// Maximum WebAssembly linear-memory pages (64 KiB each) the guest may grow to
    /// (`Manifest::with_memory_max`). `None` leaves it at extism's default.
    pub max_memory_pages: Option<u32>,
}

impl Default for HostLimits {
    fn default() -> Self {
        // Conservative defaults; a deployment can tighten/loosen these.
        Self {
            timeout: Duration::from_millis(1000),
            max_memory_pages: Some(256), // 256 * 64 KiB = 16 MiB
        }
    }
}

// ---------------------------------------------------------------------------
// Capabilities (deny-by-default)
// ---------------------------------------------------------------------------

/// The capability set granted to a plugin. Default = all denied (a pure-compute
/// plugin: no WASI, no network, no host functions).
///
/// v1's bundled plugins are capability-zero, so the store/settings host-function
/// wiring is intentionally not built yet — when a plugin needs `read_store` etc.,
/// the granted host functions are added to [`PluginHost::load_plugin`]'s builder
/// here (deny-by-default falls out of only-wiring-what-is-granted). `http_fetch`
/// maps to extism's `allowed_hosts`.
#[derive(Debug, Clone, Default)]
pub struct Capabilities {
    /// May call host functions that READ from the store.
    pub read_store: bool,
    /// May call host functions that WRITE to the store.
    pub write_store: bool,
    /// May make outbound HTTP requests — only to [`Self::allowed_hosts`].
    pub http_fetch: bool,
    /// May read/write a plugin-scoped settings area.
    pub plugin_settings: bool,
    /// Hosts the plugin may reach when `http_fetch` is granted (extism
    /// `allowed_hosts`). Empty = none (deny-by-default).
    pub allowed_hosts: Vec<String>,
}
