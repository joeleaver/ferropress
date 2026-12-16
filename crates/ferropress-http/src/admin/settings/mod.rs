//! Site settings: read + write the well-known `Setting` keys the admin's Settings
//! page exposes. Gated on [`Capability::ManageSettings`](ferropress_core::role::Capability::ManageSettings) (Administrator only).
//!
//! The wire shape is the declarative [`FormSchema`] (from `ferropress-render-form`)
//! plus a `key -> JSON value` map. The SAME schema is used to (a) render the form
//! in the wasm SPA and (b) validate a submission here — so an untrusted `PUT` can
//! only ever write keys the schema declares, with values coerced to each widget's
//! type. This is the settings counterpart to the posts handlers: state is reached
//! only through the injected [`RhypeStore`](ferropress_core::store::RhypeStore). The
//! handlers here only parse and shape; the rules and the capability check are in
//! [`service`], the layer the MCP tools call too.
//!
//! `Setting` is a plain key/value singleton (`key @unique`, `value: String`,
//! `autoload: Bool`). The typed value is JSON, stored as a String — encode on
//! write, parse on read. There is no store `upsert` verb, so a write is
//! filter-by-key then branch update-vs-create.

use axum::Json;
use axum::extract::State;
use serde::{Deserialize, Serialize};
use serde_json::Value as JsonValue;

use ferropress_render_form::{FormSchema, SettingRefs};

use super::{AdminError, AdminJson, AuthedUser};
use crate::AppState;

mod analytics;
mod reading;
pub mod service;

/// `GET`/`PUT` response: the declarative schema, the current value for every key
/// (defaults overlaid with whatever is stored), and the resolved `refs` the
/// id-valued widgets (`MediaPicker`/`EntityRef`) need to render (see
/// [`SettingRefs`]). Returning all three on write lets the client re-sync from one
/// round-trip. `refs` is empty for a schema that uses neither widget.
#[derive(Serialize)]
pub struct SettingsDto {
    pub schema: FormSchema,
    pub values: serde_json::Map<String, JsonValue>,
    pub refs: SettingRefs,
}

/// `PUT` body: a sparse map of `key -> value` edits. Unknown keys are ignored (the
/// schema is the whitelist); known keys are type-checked + normalized.
#[derive(Deserialize)]
pub struct PutSettingsRequest {
    #[serde(default)]
    pub values: serde_json::Map<String, JsonValue>,
}

/// `GET /admin/api/settings` — see [`service::get`].
pub async fn get(
    State(state): State<AppState>,
    who: AuthedUser,
) -> Result<Json<SettingsDto>, AdminError> {
    service::get(&state, &who).await.map(Json)
}

/// `PUT /admin/api/settings` — see [`service::put`].
pub async fn put(
    State(state): State<AppState>,
    who: AuthedUser,
    AdminJson(body): AdminJson<PutSettingsRequest>,
) -> Result<Json<SettingsDto>, AdminError> {
    service::put(&state, &who, &body.values).await.map(Json)
}
