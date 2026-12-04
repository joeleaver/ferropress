//! `Redirect` — old-slug -> new-target redirects, a first-class ADD (WP only
//! does this via plugins). Populated automatically on slug change and editable
//! by hand; `manual` records which (see [`crate::redirects::RedirectOrigin`]). The router/serve layer consults these to emit 301s, and the static
//! build can bake them into the host's redirect map.

use crate::value::ObjectId;

#[derive(Debug, Clone, PartialEq)]
pub struct Redirect {
    pub id: Option<ObjectId>,
    /// The old path, unique + indexed for lookup (e.g. `"/old-post"`), in the escaped form
    /// (see [`crate::redirects`]).
    pub from_path: String,
    /// The destination: a local path in the escaped form, with any `?query#fragment`, or an
    /// `http(s)` URL.
    pub to_path: String,
    /// HTTP status (301 permanent / 302 temporary).
    pub status_code: u32,
    /// `true` when an administrator added (or last edited) it through the Redirects
    /// API; `false` when it was recorded because content moved. A stored row without
    /// the field reads as `false`.
    pub manual: bool,
    /// `true` when both paths are in the escaped form; a row from before that form lacks it
    /// and holds the decoded paths (see [`crate::redirects::StoredPaths`]).
    pub escaped_paths: bool,
}
