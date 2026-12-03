//! Widgets (Appearance → Widgets).
//!
//! The DTOs mirror `ferropress-http/src/admin/widgets/mod.rs`. The write contract is
//! split, as the server's is: per-widget create / update / delete, plus ONE ordering
//! endpoint that moves listed existing ids between areas and renumbers them. Every
//! write returns the server's authoritative row(s); the screen re-seeds from them.

use std::collections::BTreeMap;

use ferropress_render_form::{FormSchema, SettingRefs};
use gloo_net::http::Request;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use web_sys::RequestCredentials;

use super::{ApiError, NETWORK_ERROR, classify};

/// One widget row: the composite GET's `widgets` entries and every write's response.
/// `rev` is the optimistic-concurrency token an update must echo as `expected_rev`.
#[derive(Clone, Debug, PartialEq, Default, Deserialize)]
pub struct WidgetRow {
    pub id: u64,
    #[serde(default)]
    pub area: String,
    #[serde(default)]
    pub widget_order: i32,
    /// The stored kind id; may name a kind this build's catalogue lacks.
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub config: Value,
    #[serde(default)]
    pub rev: i64,
}

/// One area: theme-declared, the `_inactive` parking column (`system`), or stranded
/// (holds widgets but the live theme no longer declares it: neither flag set).
#[derive(Clone, Debug, PartialEq, Default, Deserialize)]
pub struct WidgetAreaRow {
    pub key: String,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub declared: bool,
    #[serde(default)]
    pub system: bool,
}

/// One kind in the catalogue: what the "add" tray offers and the settings form schema.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct WidgetKind {
    pub id: String,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub description: String,
    pub schema: FormSchema,
}

/// `GET /admin/api/widgets` — everything the screen needs, in one payload.
#[derive(Clone, Deserialize)]
pub struct WidgetsComposite {
    #[serde(default)]
    pub areas: Vec<WidgetAreaRow>,
    #[serde(default)]
    pub widgets: Vec<WidgetRow>,
    #[serde(default)]
    pub kinds: Vec<WidgetKind>,
    #[serde(default)]
    pub refs: SettingRefs,
}

/// `POST /admin/api/widgets` body. A new widget starts untitled with its kind's
/// defaults; the server fills both.
#[derive(Debug, PartialEq, Serialize)]
pub struct CreateWidgetBody<'a> {
    pub area: &'a str,
    pub kind: &'a str,
}

/// `PUT /admin/api/widgets/{id}` body: title + config only, always precondition-checked.
#[derive(Debug, PartialEq, Serialize)]
pub struct UpdateWidgetBody<'a> {
    pub expected_rev: i64,
    pub title: &'a str,
    pub config: &'a Map<String, Value>,
}

/// `PUT /admin/api/widgets/order` body: area key → its complete id list, in order.
/// Must name every widget currently in each listed area (the server refuses a body
/// that would silently drop one it hasn't been told about).
pub type OrderBody = BTreeMap<String, Vec<u64>>;

async fn read_json<T: serde::de::DeserializeOwned>(
    req: Result<gloo_net::http::Request, gloo_net::Error>,
) -> Result<T, ApiError> {
    let req = req.map_err(|e| ApiError::Message(e.to_string()))?;
    let resp = req
        .send()
        .await
        .map_err(|_| ApiError::Message(NETWORK_ERROR.to_owned()))?;
    if !resp.ok() {
        return Err(classify(resp).await);
    }
    resp.json::<T>()
        .await
        .map_err(|e| ApiError::Message(e.to_string()))
}

/// `GET /admin/api/widgets` — areas, widgets, the kind catalogue and the pick-lists.
pub async fn get_widgets() -> Result<WidgetsComposite, ApiError> {
    read_json(
        Request::get("/admin/api/widgets")
            .credentials(RequestCredentials::SameOrigin)
            .build(),
    )
    .await
}

/// `POST /admin/api/widgets` — add a widget of `kind` to the end of `area`.
pub async fn create_widget(area: &str, kind: &str) -> Result<WidgetRow, ApiError> {
    read_json(
        Request::post("/admin/api/widgets")
            .credentials(RequestCredentials::SameOrigin)
            .json(&CreateWidgetBody { area, kind }),
    )
    .await
}

/// `PUT /admin/api/widgets/{id}` — save a widget's title and settings. A stale
/// `expected_rev` is refused (someone else saved first).
pub async fn update_widget(id: u64, body: &UpdateWidgetBody<'_>) -> Result<WidgetRow, ApiError> {
    read_json(
        Request::put(&format!("/admin/api/widgets/{id}"))
            .credentials(RequestCredentials::SameOrigin)
            .json(body),
    )
    .await
}

/// `DELETE /admin/api/widgets/{id}` — remove a widget for good.
pub async fn delete_widget(id: u64) -> Result<(), ApiError> {
    let resp = Request::delete(&format!("/admin/api/widgets/{id}"))
        .credentials(RequestCredentials::SameOrigin)
        .send()
        .await
        .map_err(|_| ApiError::Message(NETWORK_ERROR.to_owned()))?;
    if !resp.ok() {
        return Err(classify(resp).await);
    }
    Ok(())
}

/// `PUT /admin/api/widgets/order` — move/renumber; returns every widget, authoritative.
pub async fn order_widgets(body: &OrderBody) -> Result<Vec<WidgetRow>, ApiError> {
    read_json(
        Request::put("/admin/api/widgets/order")
            .credentials(RequestCredentials::SameOrigin)
            .json(body),
    )
    .await
}
