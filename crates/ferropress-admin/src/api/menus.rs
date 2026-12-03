//! Nav menus.

use serde::{Deserialize, Serialize};
use web_sys::RequestCredentials;

use gloo_net::http::Request;

use super::encode_query;
use super::{ApiError, NETWORK_ERROR, classify};

// ── nav menus ────────────────────────────────────────────────────────────────────
//
// The menu editor's DTOs mirror `ferropress-http/src/admin/menus/model.rs`. The item
// `target` REUSES `ferropress_core::LinkTarget` directly (the admin crate already deps
// core) rather than a hand-mirrored enum, so the tagged JSON can't drift and a `Term`
// (or any future variant) round-trips through GET→edit→PUT unchanged. The whole-tree PUT
// returns the reconciled [`MenuDetail`] (authoritative) — the editor re-seeds from it.

pub use ferropress_core::LinkTarget;

/// One row of `GET /admin/api/menus`.
#[derive(Clone, PartialEq, Deserialize)]
pub struct MenuSummary {
    pub id: u64,
    #[serde(default)]
    pub slug: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub item_count: usize,
}

/// The lightweight menu identity from create/update (and embedded in a location row).
#[derive(Clone, PartialEq, Deserialize)]
pub struct MenuRef {
    pub id: u64,
    #[serde(default)]
    pub slug: String,
    #[serde(default)]
    pub name: String,
}

/// A menu item's server-resolved DISPLAY: the target's title (always) + its public href
/// (`Some` only when it currently resolves — `None` = won't render in the live nav). A
/// `Custom` item carries none (its URL is the target). Output-only from the server.
#[derive(Clone, PartialEq, Deserialize)]
pub struct ResolvedTarget {
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub href: Option<String>,
    /// S4 fix-forward: a `Term` target's owning taxonomy's display label
    /// ("Categories"/"Tags") — `None` for Post/Page/Custom, or an
    /// unresolvable (deleted) term. Lets the row's kind stamp show the real
    /// taxonomy name instead of the literal word "Term" (SF14e).
    #[serde(default)]
    pub taxonomy_label: Option<String>,
}

/// One menu item on the wire — the GET response shape AND the whole-tree PUT body.
/// `id` present = an existing item; `client_id` is the payload-stable handle a child
/// references via `parent_client_id`. `resolved` is server→client only (skipped on a PUT).
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct MenuItemNode {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<u64>,
    pub client_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_client_id: Option<String>,
    pub label: String,
    pub target: LinkTarget,
    #[serde(default)]
    pub new_tab: bool,
    /// Server-computed display sidecar — read from a GET/save response, never sent in a
    /// PUT body (`skip_serializing`), so `ResolvedTarget` needs no `Serialize`.
    #[serde(default, skip_serializing)]
    pub resolved: Option<ResolvedTarget>,
}

/// `GET /admin/api/menus/{id}` (and the `PUT .../items` save response) — a menu + its
/// item forest (flat, `(item_order, id)`-ordered; the client rebuilds nesting from
/// `parent_client_id`).
#[derive(Deserialize)]
pub struct MenuDetail {
    pub id: u64,
    #[serde(default)]
    pub slug: String,
    #[serde(default)]
    pub name: String,
    /// WordPress's "Automatically add new top-level pages to this menu" flag.
    #[serde(default)]
    pub auto_add_pages: bool,
    #[serde(default)]
    pub items: Vec<MenuItemNode>,
}

/// One row of `GET /admin/api/menus/locations`: a theme location + the menu bound to it.
/// `declared: false` marks a STRANDED assignment (a binding from a theme that declared a
/// location the current one does not) — shown so it can still be cleared. (`Default` only
/// to satisfy the rinch `#[component]` macro — `MenuLocationView` takes it as a prop.)
#[derive(Clone, PartialEq, Default, Deserialize)]
pub struct MenuLocationRow {
    pub location: String,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub menu: Option<MenuRef>,
    #[serde(default)]
    pub declared: bool,
}

/// One pickable target from `GET /admin/api/menus/link-candidates` — a PUBLISHED Post,
/// Page, or Term, with the href it will resolve to. (`Default` only to satisfy the
/// rinch `#[component]` macro — `CandidateRow` takes it as a prop.) `taxonomy` /
/// `depth` are populated ONLY for `kind == "term"` (S4: they split a term candidate
/// list into per-taxonomy picker tabs and drive its indent) — `None` for Pages/Posts.
#[derive(Clone, PartialEq, Default, Deserialize)]
pub struct LinkCandidate {
    #[serde(default)]
    pub kind: String,
    pub id: u64,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub href: String,
    /// The owning taxonomy's KEY, term candidates only.
    #[serde(default)]
    pub taxonomy: Option<String>,
    /// Ancestor depth (root = 0), term candidates only.
    #[serde(default)]
    pub depth: Option<u32>,
}

/// `GET /admin/api/menus/link-candidates` response: Pages in full, Posts as a bounded,
/// searchable slice (`posts_truncated` when more exist), Terms in full (taxonomy-
/// key-sorted, then hierarchy/depth order WITHIN each taxonomy — never re-sort this
/// list, `depth` only means what it says in that order).
#[derive(Default, Clone, Deserialize)]
pub struct LinkCandidates {
    #[serde(default)]
    pub pages: Vec<LinkCandidate>,
    #[serde(default)]
    pub posts: Vec<LinkCandidate>,
    #[serde(default)]
    pub posts_truncated: bool,
    /// S1 wire groundwork for Inc-3 S4 (the menu-item picker growing
    /// Categories/Tags tabs, per the design ruling's owner call #2) — the
    /// picker modal itself does not read this yet, so it is dead until S4
    /// lands.
    #[serde(default)]
    #[allow(dead_code)]
    pub terms: Vec<LinkCandidate>,
}

#[derive(Serialize)]
struct MenuNameBody<'a> {
    name: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    slug: Option<&'a str>,
    /// Present only on an update that toggles it (create always sends `None`).
    #[serde(skip_serializing_if = "Option::is_none")]
    auto_add_pages: Option<bool>,
}

#[derive(Serialize)]
struct SaveItemsBody<'a> {
    items: &'a [MenuItemNode],
}

#[derive(Serialize)]
struct AssignLocationBody {
    menu_id: Option<u64>,
}

/// `GET /admin/api/menus` — every menu with its item count (Editor+; a 401 routes to login).
pub async fn list_menus() -> Result<Vec<MenuSummary>, ApiError> {
    let resp = Request::get("/admin/api/menus")
        .credentials(RequestCredentials::SameOrigin)
        .send()
        .await
        .map_err(|_| ApiError::Message(NETWORK_ERROR.to_owned()))?;
    if !resp.ok() {
        return Err(classify(resp).await);
    }
    resp.json::<Vec<MenuSummary>>()
        .await
        .map_err(|e| ApiError::Message(e.to_string()))
}

/// `GET /admin/api/menus/{id}` — one menu + its item forest, ready to edit.
pub async fn get_menu(id: u64) -> Result<MenuDetail, ApiError> {
    let resp = Request::get(&format!("/admin/api/menus/{id}"))
        .credentials(RequestCredentials::SameOrigin)
        .send()
        .await
        .map_err(|_| ApiError::Message(NETWORK_ERROR.to_owned()))?;
    if !resp.ok() {
        return Err(classify(resp).await);
    }
    resp.json::<MenuDetail>()
        .await
        .map_err(|e| ApiError::Message(e.to_string()))
}

/// `POST /admin/api/menus` — create a menu; returns its identity.
pub async fn create_menu(name: &str, slug: Option<&str>) -> Result<MenuRef, ApiError> {
    let built = Request::post("/admin/api/menus")
        .credentials(RequestCredentials::SameOrigin)
        .json(&MenuNameBody {
            name,
            slug,
            auto_add_pages: None,
        });
    let req = built.map_err(|e| ApiError::Message(e.to_string()))?;
    let resp = req
        .send()
        .await
        .map_err(|_| ApiError::Message(NETWORK_ERROR.to_owned()))?;
    if !resp.ok() {
        return Err(classify(resp).await);
    }
    resp.json::<MenuRef>()
        .await
        .map_err(|e| ApiError::Message(e.to_string()))
}

/// `PUT /admin/api/menus/{id}` — rename / re-slug a menu, and (when `auto_add_pages` is
/// `Some`) set its "automatically add new top-level pages" flag.
pub async fn update_menu(
    id: u64,
    name: &str,
    slug: Option<&str>,
    auto_add_pages: Option<bool>,
) -> Result<MenuRef, ApiError> {
    let built = Request::put(&format!("/admin/api/menus/{id}"))
        .credentials(RequestCredentials::SameOrigin)
        .json(&MenuNameBody {
            name,
            slug,
            auto_add_pages,
        });
    let req = built.map_err(|e| ApiError::Message(e.to_string()))?;
    let resp = req
        .send()
        .await
        .map_err(|_| ApiError::Message(NETWORK_ERROR.to_owned()))?;
    if !resp.ok() {
        return Err(classify(resp).await);
    }
    resp.json::<MenuRef>()
        .await
        .map_err(|e| ApiError::Message(e.to_string()))
}

/// `DELETE /admin/api/menus/{id}` — delete a menu (cascades its items + location bindings).
pub async fn delete_menu(id: u64) -> Result<(), ApiError> {
    let resp = Request::delete(&format!("/admin/api/menus/{id}"))
        .credentials(RequestCredentials::SameOrigin)
        .send()
        .await
        .map_err(|_| ApiError::Message(NETWORK_ERROR.to_owned()))?;
    if !resp.ok() {
        return Err(classify(resp).await);
    }
    Ok(())
}

/// `PUT /admin/api/menus/{id}/items` — reconcile the whole item forest; returns the
/// reconciled [`MenuDetail`] (authoritative: every new item carries its real id).
pub async fn save_menu_items(id: u64, items: &[MenuItemNode]) -> Result<MenuDetail, ApiError> {
    let built = Request::put(&format!("/admin/api/menus/{id}/items"))
        .credentials(RequestCredentials::SameOrigin)
        .json(&SaveItemsBody { items });
    let req = built.map_err(|e| ApiError::Message(e.to_string()))?;
    let resp = req
        .send()
        .await
        .map_err(|_| ApiError::Message(NETWORK_ERROR.to_owned()))?;
    if !resp.ok() {
        return Err(classify(resp).await);
    }
    resp.json::<MenuDetail>()
        .await
        .map_err(|e| ApiError::Message(e.to_string()))
}

/// `GET /admin/api/menus/locations` — theme locations + their current menu bindings.
pub async fn list_menu_locations() -> Result<Vec<MenuLocationRow>, ApiError> {
    let resp = Request::get("/admin/api/menus/locations")
        .credentials(RequestCredentials::SameOrigin)
        .send()
        .await
        .map_err(|_| ApiError::Message(NETWORK_ERROR.to_owned()))?;
    if !resp.ok() {
        return Err(classify(resp).await);
    }
    resp.json::<Vec<MenuLocationRow>>()
        .await
        .map_err(|e| ApiError::Message(e.to_string()))
}

/// `PUT /admin/api/menus/locations/{location}` — bind a menu to a location, or clear it
/// (`menu_id` = None).
pub async fn assign_location(location: &str, menu_id: Option<u64>) -> Result<(), ApiError> {
    let built = Request::put(&format!("/admin/api/menus/locations/{location}"))
        .credentials(RequestCredentials::SameOrigin)
        .json(&AssignLocationBody { menu_id });
    let req = built.map_err(|e| ApiError::Message(e.to_string()))?;
    let resp = req
        .send()
        .await
        .map_err(|_| ApiError::Message(NETWORK_ERROR.to_owned()))?;
    if !resp.ok() {
        return Err(classify(resp).await);
    }
    Ok(())
}

/// `GET /admin/api/menus/link-candidates` — the published Post/Page targets for the "add
/// item" picker (optionally search-filtered by `q`).
pub async fn list_link_candidates(q: Option<&str>) -> Result<LinkCandidates, ApiError> {
    let url = match q.map(str::trim).filter(|s| !s.is_empty()) {
        Some(q) => format!("/admin/api/menus/link-candidates?q={}", encode_query(q)),
        None => "/admin/api/menus/link-candidates".to_owned(),
    };
    let resp = Request::get(&url)
        .credentials(RequestCredentials::SameOrigin)
        .send()
        .await
        .map_err(|_| ApiError::Message(NETWORK_ERROR.to_owned()))?;
    if !resp.ok() {
        return Err(classify(resp).await);
    }
    resp.json::<LinkCandidates>()
        .await
        .map_err(|e| ApiError::Message(e.to_string()))
}
