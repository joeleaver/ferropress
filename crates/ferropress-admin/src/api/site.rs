//! Site settings, plugin config and theme options.

use serde::{Deserialize, Serialize};
use web_sys::RequestCredentials;

use gloo_net::http::Request;

use super::{ApiError, NETWORK_ERROR, classify};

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

/// `GET`/`PUT /admin/api/appearance/settings` response: the active theme's options, as the
/// same schema-and-values shape as the site settings, with the theme they belong to.
#[derive(Deserialize)]
pub struct ThemeSettingsDto {
    /// The theme's human label.
    pub label: String,
    /// The option keys whose value the owner saved, in declaration order; every other key in
    /// `settings.values` is the theme's default.
    pub saved: Vec<String>,
    #[serde(flatten)]
    pub settings: SettingsDto,
}

/// `GET /admin/api/appearance/settings` — the options the active theme declares, and their
/// current values (Administrator only).
pub async fn get_theme_settings() -> Result<ThemeSettingsDto, ApiError> {
    let resp = Request::get("/admin/api/appearance/settings")
        .credentials(RequestCredentials::SameOrigin)
        .send()
        .await
        .map_err(|_| ApiError::Message(NETWORK_ERROR.to_owned()))?;
    if !resp.ok() {
        return Err(classify(resp).await);
    }
    resp.json::<ThemeSettingsDto>()
        .await
        .map_err(|e| ApiError::Message(e.to_string()))
}

/// `PUT /admin/api/appearance/settings` body: the options to save (bare key → value) and
/// the options to reset to the theme's default (their stored values are deleted). The
/// server refuses a key that is in both.
#[derive(Serialize)]
struct PutThemeSettingsBody {
    values: serde_json::Map<String, serde_json::Value>,
    reset: Vec<String>,
}

/// `PUT /admin/api/appearance/settings` — save `values` and reset the `reset` keys of the
/// active theme's options, in one all-or-nothing write; returns the fresh schema, values
/// and `saved` list. The server refuses an out-of-range or unlisted value, and its
/// message is surfaced; a 401 routes back to login.
pub async fn put_theme_settings(
    values: serde_json::Map<String, serde_json::Value>,
    reset: Vec<String>,
) -> Result<ThemeSettingsDto, ApiError> {
    let built = Request::put("/admin/api/appearance/settings")
        .credentials(RequestCredentials::SameOrigin)
        .json(&PutThemeSettingsBody { values, reset });
    let req = built.map_err(|e| ApiError::Message(e.to_string()))?;
    let resp = req
        .send()
        .await
        .map_err(|_| ApiError::Message(NETWORK_ERROR.to_owned()))?;
    if !resp.ok() {
        return Err(classify(resp).await);
    }
    resp.json::<ThemeSettingsDto>()
        .await
        .map_err(|e| ApiError::Message(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The theme-options answer as the server writes it (`ThemeSettingsDto` in
    /// `admin/theme_settings`): `saved` beside the flattened schema and values.
    #[test]
    fn reads_the_servers_theme_options_with_saved() {
        let json = r#"{"theme":"aurora","label":"Aurora","saved":["layout"],
            "schema":{"sections":[]},"values":{"layout":"narrow","home_full_posts":2},
            "refs":{}}"#;
        let dto: ThemeSettingsDto = serde_json::from_str(json).unwrap();
        assert_eq!(dto.label, "Aurora");
        assert_eq!(dto.saved, ["layout"]);
        assert_eq!(dto.settings.values["home_full_posts"], 2);
    }

    /// A reset goes out as the server's `PutThemeSettingsRequest` reads it: exactly the
    /// `values` and `reset` fields (it refuses unknown fields), the key bare.
    #[test]
    fn a_reset_sends_the_key_under_reset_and_no_values() {
        let body = PutThemeSettingsBody {
            values: serde_json::Map::new(),
            reset: vec!["home_full_posts".to_owned()],
        };
        assert_eq!(
            serde_json::to_value(&body).unwrap(),
            serde_json::json!({ "values": {}, "reset": ["home_full_posts"] })
        );
    }

    /// A save sends only its values, with an empty `reset`.
    #[test]
    fn a_save_sends_values_and_an_empty_reset() {
        let mut values = serde_json::Map::new();
        values.insert("home_full_posts".to_owned(), serde_json::json!(4));
        let body = PutThemeSettingsBody {
            values,
            reset: Vec::new(),
        };
        assert_eq!(
            serde_json::to_value(&body).unwrap(),
            serde_json::json!({ "values": { "home_full_posts": 4 }, "reset": [] })
        );
    }
}
