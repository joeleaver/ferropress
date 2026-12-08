//! **Theme editing** over HTTP: the admin routes of `docs/design/theme-editing-surface.md`
//! section 7.1, over [`service`], the one service layer the admin routes and the MCP tools
//! both call (section 7).
//!
//! Every operation takes the caller's [`AuthedUser`](super::AuthedUser) and needs
//! `ManageThemes` (Administrators, by session or token alike), reads included: drafts and
//! history are an editor's view, and theme code is site-wide script (section 5.1). The
//! service checks it; the handlers only parse and answer.
//!
//! Errors use the admin's error body: `{"error": "<message>", "field"?, "problems"?}`, the
//! status being the kind (400 `invalid_input`, 403 `forbidden`, 404 `not_found`, 409
//! `conflict`). A validation failure is a 400 with `problems`, each `{severity, check,
//! path?, line?, page?, message}`. MCP answers the same errors with the kind spelled out
//! (`crate::mcp::reply`).

pub mod preview_page;
pub mod routes;
pub mod service;
pub mod wire;
mod wire_delete;
mod wire_lineage;
