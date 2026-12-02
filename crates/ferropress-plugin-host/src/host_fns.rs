//! The host functions a granted capability wires into a plugin's linker, and
//! the per-plugin `UserData` they carry.

use std::sync::Arc;

use extism::host_fn;
use serde_json::Value as JsonValue;

use ferropress_core::plugin_caps::{ContentReader, ContentWriter, PluginSettingsReader};

// The `fp_lookup_slug` host function (the `content:read` capability). The guest
// passes a slug; it returns the JSON of a [`PublishedRef`](ferropress_core::PublishedRef)
// (`{id, type, title, slug}`) when a PUBLISHED entity answers that slug, else the
// literal `null`. Backed by the [`ContentReader`] captured in `UserData`. A lookup
// error / poisoned lock degrades to `null` (the target simply reads as
// non-existent) — a capability call never aborts the guest. Wired into a plugin's
// linker only when it is granted `read_store`.
host_fn!(pub(crate) fp_lookup_slug(user_data: Arc<dyn ContentReader>; slug: String) -> String {
    let cell = user_data.get()?;
    let guard = match cell.lock() {
        Ok(g) => g,
        Err(_) => return Ok("null".to_owned()),
    };
    let json = match guard.lookup_published_slug(&slug) {
        Ok(Some(found)) => serde_json::to_string(&found).unwrap_or_else(|_| "null".to_owned()),
        Ok(None) => "null".to_owned(),
        Err(e) => {
            tracing::error!(error = %e, "fp_lookup_slug failed");
            "null".to_owned()
        }
    };
    Ok(json)
});

// The `content:write` capability's UserData: the injected [`ContentWriter`] plus
// the CALLING plugin's id, which the host passes as the `meta` NAMESPACE so every
// write nests under `meta[plugin_id]` — a plugin can't clobber another plugin's
// (or core) meta, and forging is structurally impossible (no string-joined key).
pub(crate) struct WriteBackend {
    pub(crate) writer: Arc<dyn ContentWriter>,
    pub(crate) plugin_id: String,
}

// `fp_create_page_stub` (the `content:write` capability). The guest passes a JSON
// request `{"slug","title"}`; it returns `{"id": <u64>}` for the new (or existing,
// on a slug collision) DRAFT page, or the literal `null` on any failure (a
// capability call never aborts the guest). Wired only when a plugin is granted
// `write_store` AND a `ContentWriter` backend is present.
host_fn!(pub(crate) fp_create_page_stub(user_data: WriteBackend; req: String) -> String {
    let cell = user_data.get()?;
    let guard = match cell.lock() {
        Ok(g) => g,
        Err(_) => return Ok("null".to_owned()),
    };
    let v: serde_json::Value = serde_json::from_str(&req).unwrap_or(serde_json::Value::Null);
    let slug = v.get("slug").and_then(|x| x.as_str()).unwrap_or("");
    let title = v.get("title").and_then(|x| x.as_str()).unwrap_or("");
    let json = match guard.writer.create_page_stub(slug, title) {
        Ok(id) => serde_json::json!({ "id": id }).to_string(),
        Err(e) => {
            tracing::error!(error = %e, "fp_create_page_stub failed");
            "null".to_owned()
        }
    };
    Ok(json)
});

// `fp_set_meta` (the `content:write` capability). The guest passes a JSON request
// `{"type","id","key","value"}`; the host sets that key inside the object's `meta`
// JSON UNDER the calling plugin's namespace (`meta[plugin_id][key] = value`), so a
// plugin can only ever touch its own sub-object. Returns the JSON literal `true` on
// success, `false` on any failure/denial (malformed request, non-Post/Page type,
// engine error). Wired only under `write_store` with a backend present.
host_fn!(pub(crate) fp_set_meta(user_data: WriteBackend; req: String) -> String {
    let cell = user_data.get()?;
    let guard = match cell.lock() {
        Ok(g) => g,
        Err(_) => return Ok("false".to_owned()),
    };
    let v: serde_json::Value = serde_json::from_str(&req).unwrap_or(serde_json::Value::Null);
    let ty = v.get("type").and_then(|x| x.as_str());
    let id = v.get("id").and_then(|x| x.as_u64());
    let key = v.get("key").and_then(|x| x.as_str());
    let value = v.get("value").cloned();
    let (ty, id, key, value) = match (ty, id, key, value) {
        (Some(t), Some(i), Some(k), Some(val)) => (t, i, k, val),
        _ => return Ok("false".to_owned()),
    };
    // Pass the calling plugin's id as the namespace; set_meta nests the value under
    // meta[plugin_id][key], so a plugin can only ever write its own sub-object
    // (forging another plugin's / core keys is structurally impossible).
    let json = match guard.writer.set_meta(ty, id, &guard.plugin_id, key, value) {
        Ok(()) => "true".to_owned(),
        Err(e) => {
            tracing::error!(error = %e, "fp_set_meta failed");
            "false".to_owned()
        }
    };
    Ok(json)
});

// The `plugin_settings` capability's UserData: the injected [`PluginSettingsReader`],
// the CALLING plugin's id (passed as the read namespace so a plugin can only reach its
// own config), and the plugin's schema defaults (overlaid when a value is unset).
pub(crate) struct SettingsBackend {
    pub(crate) reader: Arc<dyn PluginSettingsReader>,
    pub(crate) plugin_id: String,
    pub(crate) defaults: Arc<serde_json::Map<String, JsonValue>>,
}

// `fp_get_setting` (the `plugin_settings` capability). The guest passes a BARE config
// key (e.g. `"default_variant"`); the host reads the stored value for THIS plugin's
// namespace and, if unset, overlays the plugin's schema default — returning the
// effective value's JSON, or the literal `null` when neither a stored value nor a
// default exists. A lookup error / poisoned lock degrades to the default-or-`null` (a
// capability call never aborts the guest). Wired only under `plugin_settings` with a
// backend present.
host_fn!(pub(crate) fp_get_setting(user_data: SettingsBackend; key: String) -> String {
    let backend = user_data.get()?;
    let backend = match backend.lock() {
        Ok(g) => g,
        Err(poisoned) => poisoned.into_inner(),
    };
    // Stored value (its own namespace only); on any error treat as unset.
    let stored = backend
        .reader
        .get_setting(&backend.plugin_id, &key)
        .unwrap_or_else(|e| {
            tracing::error!(plugin = %backend.plugin_id, %key, error = %e, "fp_get_setting failed");
            None
        });
    // Effective value = stored, else the plugin's schema default, else JSON null.
    let effective = stored
        .or_else(|| backend.defaults.get(&key).cloned())
        .unwrap_or(JsonValue::Null);
    Ok(serde_json::to_string(&effective).unwrap_or_else(|_| "null".to_owned()))
});
