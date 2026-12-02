//! Loading plugins from disk: the declarative `plugin.toml` manifest, its
//! `[settings]` form and `[[hooks]]`, and the plugins-dir scan.

use std::collections::HashSet;
use std::path::Path;

use serde::Deserialize;

use ferropress_core::error::{CoreError, Result as CoreResult};
use ferropress_core::hook::HookKind;
use ferropress_render_form::FormSchema;

use crate::{Capabilities, CatalogEntry, HookRegistration, HostLimits, PluginHost};

/// A plugin's `plugin.toml`, read from each subdirectory of the plugins dir.
#[derive(Debug, Deserialize)]
struct PluginManifest {
    /// Stable plugin id (matches `BlockKind::Custom.plugin`).
    id: String,
    /// Human-facing display name (shown in the admin's plugin list). Defaults to
    /// the `id` when absent.
    #[serde(default)]
    name: Option<String>,
    /// Wasm filename, relative to the plugin's directory.
    wasm: String,
    #[serde(default)]
    capabilities: CapabilitiesManifest,
    #[serde(default)]
    hooks: Vec<HookManifest>,
    /// Block names this plugin renders — discovery metadata for the editor; the
    /// renderer routes by plugin id + the `render_block` export, so this is not
    /// load-bearing here.
    #[serde(default)]
    #[allow(dead_code)]
    blocks: Vec<String>,
    /// The plugin's declarative config form, as an inline `[settings]` table whose
    /// shape is a [`FormSchema`] (sections → fields → widgets). Held as a raw
    /// [`toml::Value`] and converted to a `FormSchema` at load ([`parse_settings_schema`])
    /// so any TOML-vs-serde edge with the internally-tagged `ControlKind` is sidestepped
    /// (the conversion routes through `serde_json`). Absent → the plugin is not
    /// configurable. Field keys are BARE (e.g. `default_variant`); the host owns the
    /// persisted `plugin.<id>.` prefix.
    #[serde(default)]
    settings: Option<toml::Value>,
}

/// `[capabilities]` table (all default-deny).
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct CapabilitiesManifest {
    read_store: bool,
    write_store: bool,
    http_fetch: bool,
    plugin_settings: bool,
    allowed_hosts: Vec<String>,
}

impl From<CapabilitiesManifest> for Capabilities {
    fn from(m: CapabilitiesManifest) -> Self {
        Capabilities {
            read_store: m.read_store,
            write_store: m.write_store,
            http_fetch: m.http_fetch,
            plugin_settings: m.plugin_settings,
            allowed_hosts: m.allowed_hosts,
        }
    }
}

/// One `[[hooks]]` entry.
#[derive(Debug, Deserialize)]
struct HookManifest {
    event: String,
    /// `"action"` or `"filter"`.
    kind: String,
    export: String,
    #[serde(default)]
    priority: i32,
}

impl PluginHost {
    /// Scan a plugins directory: each subdirectory with a `plugin.toml` is loaded
    /// (its wasm under the declared capabilities, its hooks registered). A missing
    /// directory is not an error (a deployment may run with no plugins). A single
    /// malformed plugin is logged and skipped so it can't stop the others.
    pub fn load_dir(&mut self, dir: impl AsRef<Path>) -> CoreResult<()> {
        let dir = dir.as_ref();
        if !dir.is_dir() {
            tracing::info!(dir = %dir.display(), "no plugins dir; running without plugins");
            return Ok(());
        }
        let entries = std::fs::read_dir(dir).map_err(|e| {
            CoreError::Unavailable(format!("reading plugins dir {}: {e}", dir.display()))
        })?;
        for entry in entries {
            let entry = entry
                .map_err(|e| CoreError::Unavailable(format!("reading plugins dir entry: {e}")))?;
            let sub = entry.path();
            if !sub.is_dir() {
                continue;
            }
            let manifest_path = sub.join("plugin.toml");
            if !manifest_path.exists() {
                continue;
            }
            if let Err(e) = self.load_manifest(&manifest_path) {
                // One bad plugin must not abort the rest.
                tracing::error!(path = %manifest_path.display(), error = %e, "skipping plugin");
            }
        }
        Ok(())
    }

    /// Load one plugin from its `plugin.toml` path.
    fn load_manifest(&mut self, manifest_path: &Path) -> CoreResult<()> {
        let dir = manifest_path
            .parent()
            .ok_or_else(|| CoreError::Validation("plugin.toml has no parent dir".to_owned()))?;
        let text = std::fs::read_to_string(manifest_path).map_err(|e| {
            CoreError::Unavailable(format!("reading {}: {e}", manifest_path.display()))
        })?;
        let manifest: PluginManifest = toml::from_str(&text).map_err(|e| {
            CoreError::Validation(format!("parsing {}: {e}", manifest_path.display()))
        })?;

        let wasm_path = dir.join(&manifest.wasm);
        let wasm = std::fs::read(&wasm_path)
            .map_err(|e| CoreError::Unavailable(format!("reading {}: {e}", wasm_path.display())))?;

        // Parse the plugin's inline `[settings]` config form, if any. A malformed
        // schema fails the whole plugin load (surfaced + skipped by `load_dir`)
        // rather than silently shipping an un-renderable form to the admin.
        let schema = match manifest.settings {
            Some(raw) => Some(parse_settings_schema(raw).map_err(|e| {
                CoreError::Validation(format!("plugin `{}` [settings]: {e}", manifest.id))
            })?),
            None => None,
        };

        self.load_plugin(
            &manifest.id,
            &wasm,
            manifest.capabilities.into(),
            HostLimits::default(),
            schema.as_ref(),
        )?;

        // Record catalog metadata AFTER a successful load (so a plugin that fails to
        // instantiate is not listed as configurable).
        self.catalog.insert(
            manifest.id.clone(),
            CatalogEntry {
                name: manifest.name.unwrap_or_else(|| manifest.id.clone()),
                schema,
            },
        );

        for hook in manifest.hooks {
            let kind = parse_hook_kind(&hook.kind)?;
            self.bus.register(HookRegistration {
                plugin_id: manifest.id.clone(),
                hook_name: hook.event,
                kind,
                priority: hook.priority,
                export: hook.export,
            });
        }
        tracing::info!(id = %manifest.id, "loaded plugin");
        Ok(())
    }
}

/// Convert a plugin's inline `[settings]` TOML table into a [`FormSchema`] and
/// validate it. The conversion routes through `serde_json` (TOML value → JSON value →
/// `FormSchema`) rather than deserializing `FormSchema` straight from TOML: `ControlKind`
/// is an internally-tagged enum, and going via a self-describing JSON value sidesteps
/// any TOML/serde tag-buffering edge. Validation rejects an empty schema and a
/// duplicate/blank field key (the field key is the persisted `Setting` sub-key).
pub(crate) fn parse_settings_schema(raw: toml::Value) -> CoreResult<FormSchema> {
    let json = serde_json::to_value(&raw)
        .map_err(|e| CoreError::Validation(format!("not representable as JSON: {e}")))?;
    let schema: FormSchema = serde_json::from_value(json)
        .map_err(|e| CoreError::Validation(format!("not a valid form schema: {e}")))?;

    let mut seen: HashSet<&str> = HashSet::new();
    let mut fields = 0usize;
    for field in schema.fields() {
        fields += 1;
        if field.key.trim().is_empty() {
            return Err(CoreError::Validation(
                "a settings field has an empty key".to_owned(),
            ));
        }
        if !seen.insert(field.key.as_str()) {
            return Err(CoreError::Validation(format!(
                "duplicate settings field key {:?}",
                field.key
            )));
        }
    }
    if fields == 0 {
        return Err(CoreError::Validation(
            "declares no fields (an empty settings form)".to_owned(),
        ));
    }
    Ok(schema)
}

/// Map a manifest hook-kind string to [`HookKind`].
fn parse_hook_kind(s: &str) -> CoreResult<HookKind> {
    match s {
        "action" => Ok(HookKind::Action),
        "filter" => Ok(HookKind::Filter),
        other => Err(CoreError::Validation(format!(
            "unknown hook kind {other:?} (expected \"action\" or \"filter\")"
        ))),
    }
}
