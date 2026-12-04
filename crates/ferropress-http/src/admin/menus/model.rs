//! The Menus API's wire shapes. Request types are plain `serde` data (no transport
//! types), so the HTTP handlers and any other admin surface (MCP) deserialize the same
//! shapes and hand them to [`super::service`].

use serde::{Deserialize, Serialize};

use ferropress_core::LinkTarget;

/// One row in the menu list (id + name + slug + how many items it holds).
#[derive(Serialize)]
pub struct MenuSummary {
    pub id: u64,
    pub slug: String,
    pub name: String,
    pub item_count: usize,
}

/// The lightweight menu identity returned by create/update.
#[derive(Serialize)]
pub struct MenuRef {
    pub id: u64,
    pub slug: String,
    pub name: String,
}

/// A menu + its full item forest (flat, in `(item_order, id)` order — the client
/// rebuilds the nesting by grouping on `parent_client_id`).
#[derive(Serialize)]
pub struct MenuDetail {
    pub id: u64,
    pub slug: String,
    pub name: String,
    /// WordPress's "Automatically add new top-level pages to this menu" flag (stored in
    /// `Menu.meta.auto_add_pages`). Echoed so the editor reflects the persisted state.
    pub auto_add_pages: bool,
    /// The menu's revision (`Menu.meta._rev`): it moves when a change to the item tree
    /// completes (a save, an added or auto-added item) and on every location (re)binding;
    /// a save that fails partway leaves it unmoved until the (idempotent) save is
    /// resubmitted and completes. A client that
    /// sends it back with a whole-tree save ([`SaveItemsRequest::rev`]) has the save
    /// refused if the menu changed since it read it, instead of overwriting that change.
    pub rev: i64,
    pub items: Vec<MenuItemNode>,
}

/// A menu item's target resolved for DISPLAY in the admin editor — the target's human
/// title and its public href. Server→client only (the whole-tree PUT never sends it
/// back; it is `skip_serializing_if` empty and ignored on input). `title` is
/// publish-state-INDEPENDENT (a draft Post/Page still shows its title so the author
/// knows what the item points at); `href` is `Some` ONLY when the target currently
/// resolves publicly (a published Post/Page), matching the compose-time resolution —
/// so `href: None` is the editor's signal that the item won't render in the live nav.
/// A `Custom` item carries no sidecar (its URL is already in the `target`).
#[derive(Clone, Serialize, Deserialize)]
pub struct ResolvedTarget {
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub href: Option<String>,
    /// S4 fix-forward: a `Term` target's OWNING TAXONOMY's display label
    /// (`"Categories"`, `"Tags"`) — Post/Page/Custom leave this `None`. Exists
    /// so the admin's row "kind" stamp can show the real taxonomy name instead
    /// of the literal word "Term" (SF14e) without a second round-trip; the
    /// SAME `AppState::taxonomies` snapshot `title`/`href` already read below.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub taxonomy_label: Option<String>,
}

/// One menu item on the wire — used BOTH in the GET response and the whole-tree
/// PUT. `id` is `Some` for an existing item (absent = a brand-new one to create);
/// `client_id` is the payload-stable handle a child references via
/// `parent_client_id` (the server maps `client_id -> ObjectId` as it creates new
/// items, so a new child can resolve its new parent in one pass). `target` is the
/// serde-tagged `LinkTarget` (`{"kind":"page","id":5}` etc.). `resolved` is a
/// server-computed display sidecar (see [`ResolvedTarget`]); it is output-only —
/// omitted from a PUT body and ignored if a client sends one.
#[derive(Serialize, Deserialize)]
pub struct MenuItemNode {
    #[serde(default)]
    pub id: Option<u64>,
    pub client_id: String,
    #[serde(default)]
    pub parent_client_id: Option<String>,
    pub label: String,
    pub target: LinkTarget,
    #[serde(default)]
    pub new_tab: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolved: Option<ResolvedTarget>,
}

/// `POST /menus` body.
#[derive(Deserialize)]
pub struct CreateMenuRequest {
    pub name: String,
    /// An explicit slug; when absent/empty a slug is derived from the name.
    #[serde(default)]
    pub slug: Option<String>,
}

/// `PUT /menus/{id}` body.
#[derive(Deserialize)]
pub struct UpdateMenuRequest {
    /// The new name (absent = keep the current one).
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub slug: Option<String>,
    /// When present, sets `Menu.meta.auto_add_pages` (absent = leave it unchanged).
    #[serde(default)]
    pub auto_add_pages: Option<bool>,
}

/// `PUT /menus/{id}/items` body — the FULL desired item forest.
#[derive(Deserialize)]
pub struct SaveItemsRequest {
    pub items: Vec<MenuItemNode>,
    /// The [`MenuDetail::rev`] the forest was edited from. Required: absent, the save is
    /// refused with a 400 on `rev`; when the menu's current revision differs, with a 409
    /// (nothing written either way), so a change made in between (another editor's save,
    /// an agent's added item, an auto-added page) isn't silently dropped by this
    /// whole-tree replace. An `Option` on the wire only so a missing `rev` gets that
    /// field-attributed 400 rather than a generic body-parse error.
    #[serde(default)]
    pub rev: Option<i64>,
}

/// Add ONE item to a menu without resending its whole tree: the item goes under
/// `parent_item_id` (absent: the top level, or the parent of the item it is placed
/// next to), right after `after_item_id` or right before `before_item_id` (neither:
/// last among its siblings). Item ids are the `id`s [`MenuDetail::items`] carries.
#[derive(Deserialize)]
pub struct AddItemRequest {
    pub target: LinkTarget,
    /// The item's text; absent/empty uses the target's title (required for a `custom`
    /// target, which has none).
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub new_tab: bool,
    #[serde(default)]
    pub parent_item_id: Option<u64>,
    #[serde(default)]
    pub after_item_id: Option<u64>,
    #[serde(default)]
    pub before_item_id: Option<u64>,
}

/// The answer to an [`AddItemRequest`]: the new item's id and the whole menu after it.
#[derive(Serialize)]
pub struct AddItemResponse {
    pub item_id: u64,
    pub menu: MenuDetail,
}

/// `GET /admin/api/menus/link-candidates` query: an optional title/href search `q`
/// and a `limit` on the Post slice.
#[derive(Deserialize)]
pub struct LinkCandidateQuery {
    #[serde(default)]
    pub q: Option<String>,
    #[serde(default)]
    pub limit: Option<usize>,
}

/// One pickable menu target: a PUBLISHED Post/Page, or a live taxonomy Term, with the
/// href a [`LinkTarget::Post`]/[`LinkTarget::Page`]/[`LinkTarget::Term`] pointing at it
/// will resolve to. (The stored target is only the id; `href` is display sugar so the
/// picker can show what it links to — for a term this is its ONLY source: the client
/// must never re-derive a term's archive path itself.) `taxonomy`/`depth` are `Some`
/// ONLY for `kind: "term"` (the owning taxonomy's key, so the client can split one flat
/// term list into per-taxonomy tabs; the term's ancestor depth within it, 0 = root, so
/// the picker can indent the same way the Terms admin list does) — both absent (and
/// omitted from the wire) for a page/post row, which has neither concept.
#[derive(Serialize)]
pub struct LinkCandidate {
    pub kind: &'static str,
    pub id: u64,
    pub title: String,
    pub href: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub taxonomy: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub depth: Option<u32>,
}

/// `GET /admin/api/menus/link-candidates` response: Pages in full (few, hierarchical),
/// Posts as a bounded slice (unbounded in a real blog), Terms in full (small, and the
/// hierarchy matters for choosing — mirrors Pages), with a truncation flag so the UI
/// can prompt a narrower search.
#[derive(Serialize)]
pub struct LinkCandidatesResponse {
    pub pages: Vec<LinkCandidate>,
    pub posts: Vec<LinkCandidate>,
    pub posts_truncated: bool,
    pub terms: Vec<LinkCandidate>,
}

/// One row of the *assign a menu to a location* surface: a theme-declared location, its
/// human label, and the menu currently bound to it (if any).
#[derive(Serialize)]
pub struct MenuLocationRow {
    pub location: String,
    pub label: String,
    pub menu: Option<MenuRef>,
    /// `true` when the active theme declares this location; `false` marks a STRANDED
    /// assignment (a binding left over from a theme that declared a location the current one
    /// does not) — surfaced so it can still be cleared, WP-style.
    pub declared: bool,
}

/// `PUT /menus/locations/{location}` body: the menu to bind (or `null`/absent to clear).
#[derive(Deserialize)]
pub struct AssignLocationRequest {
    #[serde(default)]
    pub menu_id: Option<u64>,
}

/// `PUT /menus/locations/{location}` response: the resulting binding.
#[derive(Serialize)]
pub struct AssignLocationResponse {
    pub location: String,
    pub menu: Option<MenuRef>,
}
