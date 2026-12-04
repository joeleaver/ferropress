//! Widget tools: the sidebar and footer widgets of *Appearance → Widgets*. Each one
//! calls [`crate::admin::widgets::service`], the code the admin's Widgets screen runs,
//! as the token's user (`ManageWidgets`: Editors and Administrators).

use std::collections::BTreeMap;

use axum::http::request::Parts;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::CallToolResult;
use rmcp::schemars::{self, JsonSchema};
use rmcp::{ErrorData, handler::server::tool::Extension, tool, tool_router};
use serde::Deserialize;
use serde_json::{Map, Value, json};

use crate::admin::widgets::service;
use crate::admin::widgets::{CreateWidgetRequest, UpdateWidgetRequest};

use super::FerropressMcp;
use super::edit::ById;
use super::reply::{caller, refused, reply};

/// `create_widget` arguments.
#[derive(Debug, Deserialize, JsonSchema)]
pub(super) struct CreateWidget {
    /// The area to put it in: an area `key` from list_widgets (e.g. "sidebar"), or
    /// "_inactive" to park it unshown. It is added at the end of that area.
    pub area: String,
    /// The widget kind: an `id` from list_widgets' `kinds` (e.g. "text", "recent_posts").
    pub kind: String,
    /// The heading shown above the widget ("" or left out: no heading).
    #[serde(default)]
    pub title: Option<String>,
    /// The kind's settings, `key -> value`, using the field keys and types of that kind's
    /// `schema` in list_widgets. Keys left out take the schema's defaults.
    #[serde(default)]
    pub config: Option<Map<String, Value>>,
}

/// `update_widget` arguments.
#[derive(Debug, Deserialize, JsonSchema)]
pub(super) struct UpdateWidget {
    /// The widget's id, from list_widgets.
    pub id: u64,
    /// The widget's `rev` as you last read it from list_widgets (or a write's answer).
    /// If the widget changed since, the update is refused as a conflict: read it again.
    pub expected_rev: i64,
    /// The new heading ("" removes it). Left out: unchanged.
    #[serde(default)]
    pub title: Option<String>,
    /// Settings to change, `key -> value`, per the kind's `schema`. Keys you leave out
    /// keep their current values. Left out entirely: settings unchanged. To return a
    /// setting to its default, send the field's `default` from the schema.
    #[serde(default)]
    pub config: Option<Map<String, Value>>,
}

/// `reorder_widgets` arguments.
#[derive(Debug, Deserialize, JsonSchema)]
pub(super) struct ReorderWidgets {
    /// `area key -> [widget id, …]` in the order to show them, for each area you change.
    /// Each area you list must list every widget now in it (unless you list that widget
    /// under another area, which moves it there). Areas you don't list are unchanged.
    pub areas: BTreeMap<String, Vec<u64>>,
}

#[tool_router(router = widgets_router, vis = "pub(super)")]
impl FerropressMcp {
    #[tool(
        description = "List the site's widgets and what can go where. Answers `areas` (each `key`, `label`; `declared: true` means the active theme shows it on the site, `system: true` is the \"_inactive\" parking area that is never shown, any other is a stranded area no theme shows), `widgets` (each `id`, `area`, `widget_order` within the area, `kind`, `title`, `config`, and `rev` for update_widget), `kinds` (each `id`, `label`, `description` and the `schema` of its config fields), and `refs`: `entity_options` lists, per entity (e.g. \"menu\"), the objects a config field of type entity-ref can name (use the option's id as the value), and `media` describes the media items image fields now point at, keyed by media id (upload images with upload_media; a media field's value is the media id).",
        annotations(read_only_hint = true)
    )]
    async fn list_widgets(
        &self,
        Extension(parts): Extension<Parts>,
    ) -> Result<CallToolResult, ErrorData> {
        let who = caller(&parts)?;
        reply(service::board(&self.state, &who).await)
    }

    #[tool(
        description = "Add a widget to the end of an area. Answers the widget as stored (its id, `rev` 0, and its full config with defaults filled in). The public site shows it at once when the area is one the theme declares."
    )]
    async fn create_widget(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(args): Parameters<CreateWidget>,
    ) -> Result<CallToolResult, ErrorData> {
        let who = caller(&parts)?;
        let body = CreateWidgetRequest {
            area: args.area,
            kind: args.kind,
            title: args.title,
            config: args.config,
        };
        reply(service::create(&self.state, &who, body).await)
    }

    #[tool(
        description = "Change a widget's title and/or settings (not its area or position: use reorder_widgets). Needs the widget's current `rev`. Answers the widget as stored, with its new `rev`."
    )]
    async fn update_widget(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(args): Parameters<UpdateWidget>,
    ) -> Result<CallToolResult, ErrorData> {
        let who = caller(&parts)?;
        let current = match service::get(&self.state, &who, args.id).await {
            Ok(current) => current,
            Err(e) => return Ok(refused(e)),
        };
        // The admin form always submits the whole config; a partial one here keeps the
        // current value of every key it leaves out. The rev check still guards the read.
        let mut config = match current.config {
            Value::Object(map) => map,
            _ => Map::new(),
        };
        config.extend(args.config.unwrap_or_default());
        let body = UpdateWidgetRequest {
            expected_rev: args.expected_rev,
            title: args.title.unwrap_or(current.title),
            config,
        };
        reply(service::update(&self.state, &who, args.id, body).await)
    }

    #[tool(
        description = "Delete a widget for good, settings and all. To take a widget off the site but keep it, move it to the \"_inactive\" area with reorder_widgets instead.",
        annotations(destructive_hint = true)
    )]
    async fn delete_widget(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(ById { id }): Parameters<ById>,
    ) -> Result<CallToolResult, ErrorData> {
        let who = caller(&parts)?;
        reply(
            service::delete(&self.state, &who, id)
                .await
                .map(|()| json!({ "deleted": id })),
        )
    }

    #[tool(
        description = "Set the order of widgets within areas, and move widgets between areas: list each area you change with its widget ids in order. To move a widget, list it under its new area (and leave it out of its old area's list, if you list that one). Never creates or deletes. Refused if a listed area has a widget you didn't list anywhere (someone added one: read list_widgets again). Answers every widget, in order, as `widgets`."
    )]
    async fn reorder_widgets(
        &self,
        Extension(parts): Extension<Parts>,
        Parameters(ReorderWidgets { areas }): Parameters<ReorderWidgets>,
    ) -> Result<CallToolResult, ErrorData> {
        let who = caller(&parts)?;
        reply(
            service::reorder(&self.state, &who, &areas)
                .await
                .map(|widgets| json!({ "widgets": widgets })),
        )
    }
}
