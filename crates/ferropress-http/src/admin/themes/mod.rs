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

use std::sync::{Arc, RwLock};

use ferropress_serve::themes::stored::LocalThemes;

pub mod routes;
pub mod service;
pub mod wire;

/// What this instance's themes dir holds ([`LocalThemes`]), kept from the boot scan and
/// replaced after every theme-development reload, so a request can say what the answering
/// instance's own files are (`list_themes`'s `this_server`, and `rebase_theme` with
/// `onto_disk_base`). Cheap to clone: every clone shares one value.
///
/// Empty until the composition root first [`set`](Self::set)s it: an instance with no
/// themes dir has no folders, and says so.
#[derive(Clone, Default)]
pub struct LocalThemesHandle(Arc<RwLock<Arc<LocalThemes>>>);

impl LocalThemesHandle {
    /// Replace what this instance's folders are.
    pub fn set(&self, local: LocalThemes) {
        *self.0.write().unwrap_or_else(|e| e.into_inner()) = Arc::new(local);
    }

    /// What this instance's folders are now.
    pub fn current(&self) -> Arc<LocalThemes> {
        Arc::clone(&self.0.read().unwrap_or_else(|e| e.into_inner()))
    }
}
