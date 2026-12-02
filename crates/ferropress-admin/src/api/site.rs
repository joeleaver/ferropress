//! Media, site settings and plugin config.

use serde::{Deserialize, Serialize};
use web_sys::{FormData, RequestCredentials};

use gloo_net::http::Request;

use super::{ApiError, NETWORK_ERROR, classify};

/// `POST /admin/api/media` response. `url` (`/media/{uuid}`) is what the editor
/// inserts as the image `src`; `id` is the Media's handle, echoed back as
/// `featured_media` to set the relation. (The server also returns dimensions +
/// mime; serde ignores the fields we don't use.)
#[derive(Deserialize)]
pub struct UploadResponse {
    #[serde(default)]
    pub id: u64,
    #[serde(default)]
    pub url: String,
}

/// `POST /admin/api/media` — upload an image as multipart (`file` + `alt`). The
/// browser sets the `multipart/form-data` boundary from the `FormData` body, so we
/// must NOT set a content-type header. Returns the new media's id + served URL; a 401
/// routes back to login.
pub async fn upload_media(form: FormData) -> Result<UploadResponse, ApiError> {
    let req = Request::post("/admin/api/media")
        .credentials(RequestCredentials::SameOrigin)
        .body(form)
        .map_err(|e| ApiError::Message(e.to_string()))?;
    let resp = req
        .send()
        .await
        .map_err(|_| ApiError::Message(NETWORK_ERROR.to_owned()))?;
    if !resp.ok() {
        return Err(classify(resp).await);
    }
    resp.json::<UploadResponse>()
        .await
        .map_err(|e| ApiError::Message(e.to_string()))
}

/// One row of `GET /admin/api/media` — the media library, for the picker grid. `url`
/// (`/media/{uuid}`) is the thumbnail src; `id` is the Media handle a picker writes
/// back into a `MediaPicker` value. (`Default` exists only to satisfy the rinch
/// `#[component]` macro — `MediaCell` takes a `MediaSummary` prop.)
#[derive(Clone, PartialEq, Default, Deserialize)]
pub struct MediaSummary {
    pub id: u64,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub filename: String,
    #[serde(default)]
    pub alt: String,
    #[serde(default)]
    pub uploaded_at: Option<i64>,
}

/// `GET /admin/api/media` — the media library, newest first (Author+; a 401 routes
/// back to login, a 403 surfaces as a message).
pub async fn list_media() -> Result<Vec<MediaSummary>, ApiError> {
    let resp = Request::get("/admin/api/media")
        .credentials(RequestCredentials::SameOrigin)
        .send()
        .await
        .map_err(|_| ApiError::Message(NETWORK_ERROR.to_owned()))?;
    if !resp.ok() {
        return Err(classify(resp).await);
    }
    resp.json::<Vec<MediaSummary>>()
        .await
        .map_err(|e| ApiError::Message(e.to_string()))
}

/// `GET`/`PUT /admin/api/settings` response: the declarative schema (rendered by
/// `ferropress-form-view`) + the current `key -> value` map. `FormSchema` is the
/// shared rinch-free type from `ferropress-render-form`.
#[derive(Deserialize)]
pub struct SettingsDto {
    #[serde(default)]
    pub schema: ferropress_render_form::FormSchema,
    #[serde(default)]
    pub values: serde_json::Map<String, serde_json::Value>,
    /// Resolved references the id-valued widgets need to render: `EntityRef` dropdown
    /// options + `MediaPicker` thumbnail URLs. Empty for a schema that uses neither.
    #[serde(default)]
    pub refs: ferropress_render_form::SettingRefs,
}

/// `PUT /admin/api/settings` body — a sparse map of edits (the server whitelists to
/// the schema's keys).
#[derive(Serialize)]
struct PutSettingsBody {
    values: serde_json::Map<String, serde_json::Value>,
}

/// `GET /admin/api/settings` — the settings schema + current values (Administrator
/// only; a 401 routes back to login, a 403 surfaces as a message).
pub async fn get_settings() -> Result<SettingsDto, ApiError> {
    let resp = Request::get("/admin/api/settings")
        .credentials(RequestCredentials::SameOrigin)
        .send()
        .await
        .map_err(|_| ApiError::Message(NETWORK_ERROR.to_owned()))?;
    if !resp.ok() {
        return Err(classify(resp).await);
    }
    resp.json::<SettingsDto>()
        .await
        .map_err(|e| ApiError::Message(e.to_string()))
}

/// `PUT /admin/api/settings` — persist edited values; returns the fresh schema +
/// values. On a validation failure the server's `{ error }` message is surfaced
/// verbatim; a 401 routes back to login.
pub async fn put_settings(
    values: serde_json::Map<String, serde_json::Value>,
) -> Result<SettingsDto, ApiError> {
    let built = Request::put("/admin/api/settings")
        .credentials(RequestCredentials::SameOrigin)
        .json(&PutSettingsBody { values });
    let req = built.map_err(|e| ApiError::Message(e.to_string()))?;
    let resp = req
        .send()
        .await
        .map_err(|_| ApiError::Message(NETWORK_ERROR.to_owned()))?;
    if !resp.ok() {
        return Err(classify(resp).await);
    }
    resp.json::<SettingsDto>()
        .await
        .map_err(|e| ApiError::Message(e.to_string()))
}

// ── plugin config ────────────────────────────────────────────────────────────────

/// A configurable plugin, as listed by `GET /admin/api/plugins`. Reuses the shared
/// rinch-free `PluginDescriptor` from `ferropress-render-form` (server → client),
/// so the list shape has a single source of truth.
pub use ferropress_render_form::PluginDescriptor;

/// `GET /admin/api/plugins` — the installed plugins (Administrator only; a 401 routes
/// back to login, a 403 surfaces as a message).
pub async fn list_plugins() -> Result<Vec<PluginDescriptor>, ApiError> {
    let resp = Request::get("/admin/api/plugins")
        .credentials(RequestCredentials::SameOrigin)
        .send()
        .await
        .map_err(|_| ApiError::Message(NETWORK_ERROR.to_owned()))?;
    if !resp.ok() {
        return Err(classify(resp).await);
    }
    resp.json::<Vec<PluginDescriptor>>()
        .await
        .map_err(|e| ApiError::Message(e.to_string()))
}

/// `GET /admin/api/plugins/{id}/settings` — a plugin's config schema + current values
/// (the SAME `SettingsDto` shape as site settings, rendered by the same form).
pub async fn get_plugin_settings(id: &str) -> Result<SettingsDto, ApiError> {
    let resp = Request::get(&format!("/admin/api/plugins/{id}/settings"))
        .credentials(RequestCredentials::SameOrigin)
        .send()
        .await
        .map_err(|_| ApiError::Message(NETWORK_ERROR.to_owned()))?;
    if !resp.ok() {
        return Err(classify(resp).await);
    }
    resp.json::<SettingsDto>()
        .await
        .map_err(|e| ApiError::Message(e.to_string()))
}

/// `PUT /admin/api/plugins/{id}/settings` — persist edited plugin config; returns the
/// fresh schema + values. A validation failure surfaces the server message; a 401
/// routes back to login.
pub async fn put_plugin_settings(
    id: &str,
    values: serde_json::Map<String, serde_json::Value>,
) -> Result<SettingsDto, ApiError> {
    let built = Request::put(&format!("/admin/api/plugins/{id}/settings"))
        .credentials(RequestCredentials::SameOrigin)
        .json(&PutSettingsBody { values });
    let req = built.map_err(|e| ApiError::Message(e.to_string()))?;
    let resp = req
        .send()
        .await
        .map_err(|_| ApiError::Message(NETWORK_ERROR.to_owned()))?;
    if !resp.ok() {
        return Err(classify(resp).await);
    }
    resp.json::<SettingsDto>()
        .await
        .map_err(|e| ApiError::Message(e.to_string()))
}
