//! Enlarge on click: the script that opens a picture full size in an overlay, served at
//! [`ferropress_core::ENLARGE_SCRIPT_PATH`]. The renderer bakes a picture that enlarges as a
//! plain link to its own full-size file and names this script after it; the script only
//! decorates that link, so every picture works without it (`docs/themes.md`, "Enlarge on
//! click").

/// The overlay script: plain JavaScript, no dependencies.
pub const ENLARGE_SCRIPT: &str = include_str!("enlarge.js");
/// The script's `Content-Type`.
pub const ENLARGE_SCRIPT_CONTENT_TYPE: &str = "text/javascript; charset=utf-8";

#[cfg(test)]
mod tests;
