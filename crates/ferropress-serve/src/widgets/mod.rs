//! Widgets: the closed kind registry ([`specs`]), the data each kind reads
//! ([`sources`]), the per-kind body renderers ([`render`]), and the pre-rendered
//! board the public chrome frames every page's widget areas from ([`board`]).

mod board;
mod render;
mod sources;
mod specs;
#[cfg(test)]
mod specs_tests;

pub use board::{INACTIVE_AREA, WidgetBoard, WidgetCtx, WidgetHandle, load_widget_board};
pub use specs::{WidgetSpec, widget_specs};
