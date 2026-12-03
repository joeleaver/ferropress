//! The widget board: every rendering area's widgets, pre-rendered.
//!
//! Widgets are live chrome, like nav menus: a page's cached envelope holds only its
//! theme-agnostic body, and the areas are framed around it at request time from this
//! board. Unlike menus, a widget's body can depend on the whole site (the newest posts,
//! term counts, approved comments), so the board renders every widget's body ONCE per
//! build, never per request. The regen loop rebuilds it on a `Widget` change and on any
//! change to a type the placed widgets read ([`WidgetBoard::depends_on`]); the next request
//! on every page then shows the new areas, with no page-cache eviction.

use std::collections::BTreeMap;
use std::sync::Arc;

use ferropress_core::WIDGET_TYPE;
use ferropress_core::error::Result;
use ferropress_core::store::RhypeStore;
use ferropress_core::value::{Object, TypeName, Value};
use parking_lot::RwLock;
use serde::Serialize;

use super::render::WidgetConfig;
use super::sources::{Needs, Referenced, Sources, load_sources};
use super::specs::{WidgetSpec, widget_specs};
use crate::content::str_field;

/// The reserved parking area (WordPress's "Inactive Widgets"): its widgets are kept but
/// never rendered. Shared with the admin API, which owns the `_`-prefix reservation.
pub const INACTIVE_AREA: &str = "_inactive";

/// One rendered widget as the theme sees it: `{% for w in widgets.<area> %}`. The theme
/// supplies the wrapper and heading; `html` is the body, already escaped/sanitized, emitted
/// with `| safe`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct WidgetCtx {
    pub id: u64,
    /// The registry kind id (`"recent_posts"`, …), for a theme's wrapper class.
    pub kind: String,
    /// The plain-text title; empty means no heading. Escaped by the theme's autoescape.
    pub title: String,
    pub html: String,
}

/// Every rendering area's widgets in display order, plus what they read.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct WidgetBoard {
    areas: BTreeMap<String, Vec<WidgetCtx>>,
    needs: Needs,
}

impl WidgetBoard {
    /// Area key → its rendered widgets. An area with nothing to show is absent, so a
    /// theme's `{% if widgets.sidebar %}` cleanly drops the whole region.
    pub fn areas(&self) -> &BTreeMap<String, Vec<WidgetCtx>> {
        &self.areas
    }

    /// Whether a change to a `type_name` row can change this board: always for a `Widget`,
    /// otherwise only when a placed widget reads that type.
    pub fn depends_on(&self, type_name: &str) -> bool {
        type_name == WIDGET_TYPE || self.needs.depends_on(type_name)
    }
}

/// One stored widget row, parsed.
struct Row {
    id: u64,
    area: String,
    order: i64,
    kind: String,
    title: String,
    config: WidgetConfig,
}

fn parse_row(obj: &Object) -> Row {
    let order = match obj.get("widget_order") {
        Some(Value::I32(n)) => i64::from(*n),
        Some(Value::I64(n)) => *n,
        Some(Value::U64(n)) => i64::try_from(*n).unwrap_or(i64::MAX),
        _ => 0,
    };
    let config = match obj.get("config") {
        Some(Value::Json(serde_json::Value::Object(map))) => map.clone(),
        _ => WidgetConfig::new(),
    };
    Row {
        id: obj.id.0,
        area: str_field(obj, "area").trim().to_owned(),
        order,
        kind: str_field(obj, "kind"),
        title: str_field(obj, "title").trim().to_owned(),
        config,
    }
}

/// Build the board from the store: read every `Widget`, drop the parking area, order each
/// area by `(widget_order, id)`, load exactly the data the remaining kinds read, and render.
/// A row of a kind this build does not know (written by a newer or older build) is skipped
/// and logged, never fatal: its area still renders the rest.
pub async fn load_widget_board(store: &Arc<dyn RhypeStore>) -> Result<WidgetBoard> {
    let specs = widget_specs();
    let spec_of = |kind: &str| specs.iter().find(|s| s.kind == kind);

    let mut rows: Vec<Row> = store
        .scan(&TypeName::from(WIDGET_TYPE))
        .await?
        .iter()
        .map(parse_row)
        .filter(|r| !r.area.is_empty() && r.area != INACTIVE_AREA)
        .collect();
    rows.sort_by(|a, b| (&a.area, a.order, a.id).cmp(&(&b.area, b.order, b.id)));

    let mut needs = Needs::NONE;
    let mut referenced = Referenced::default();
    let mut placed: Vec<(&WidgetSpec, Row)> = Vec::new();
    for row in rows {
        let Some(spec) = spec_of(&row.kind) else {
            tracing::warn!(id = row.id, kind = %row.kind, "skipping a widget of an unknown kind");
            continue;
        };
        needs = needs.union(spec.needs);
        if let Some(id) = row.config.get("menu").and_then(serde_json::Value::as_u64)
            && spec.needs.menus
        {
            referenced.menus.insert(id);
        }
        if let Some(id) = row.config.get("media").and_then(serde_json::Value::as_u64)
            && spec.needs.media
        {
            referenced.media.insert(id);
        }
        placed.push((spec, row));
    }

    let sources = load_sources(store, needs, &referenced).await?;
    Ok(render_board(&placed, &sources, needs))
}

fn render_board(placed: &[(&WidgetSpec, Row)], sources: &Sources, needs: Needs) -> WidgetBoard {
    let mut areas: BTreeMap<String, Vec<WidgetCtx>> = BTreeMap::new();
    for (spec, row) in placed {
        if let Some(html) = (spec.render)(&row.config, sources) {
            areas.entry(row.area.clone()).or_default().push(WidgetCtx {
                id: row.id,
                kind: row.kind.clone(),
                title: row.title.clone(),
                html,
            });
        }
    }
    WidgetBoard { areas, needs }
}

/// A cheaply-cloneable handle to the live [`WidgetBoard`], shared by the read path (which
/// frames every page's areas from it) and the regen loop (its sole writer). Reads clone the
/// inner `Arc` under a short read lock; a rebuild swaps it under a short write lock.
#[derive(Clone)]
pub struct WidgetHandle(Arc<RwLock<Arc<WidgetBoard>>>);

impl WidgetHandle {
    pub fn new(initial: WidgetBoard) -> Self {
        Self(Arc::new(RwLock::new(Arc::new(initial))))
    }

    /// The current board. Hold the `Arc` for one render.
    pub fn current(&self) -> Arc<WidgetBoard> {
        Arc::clone(&self.0.read())
    }

    pub fn set(&self, next: WidgetBoard) {
        *self.0.write() = Arc::new(next);
    }
}

impl Default for WidgetHandle {
    /// An empty board: the state before the store is read.
    fn default() -> Self {
        Self::new(WidgetBoard::default())
    }
}
