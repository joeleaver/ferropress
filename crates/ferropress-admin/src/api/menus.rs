//! Nav menus.

use serde::{Deserialize, Serialize};
use web_sys::RequestCredentials;

use gloo_net::http::Request;

use super::encode_query;
use super::{ApiError, ErrorBody, NETWORK_ERROR, classify, rejection_from};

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
    /// The menu's revision: the editor keeps the one it loaded (or last saved) and
    /// sends it back with [`save_menu_items`], so a save over a change made since is
    /// refused instead of silently dropping that change.
    pub rev: i64,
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
    /// Always present on a create; on an update, only when the name changed.
    #[serde(skip_serializing_if = "Option::is_none")]
    name: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    slug: Option<&'a str>,
    /// Present only on an update that changes it (create always sends `None`).
    #[serde(skip_serializing_if = "Option::is_none")]
    auto_add_pages: Option<bool>,
}

/// What an editor save changes about a menu itself (`PUT /admin/api/menus/{id}`): each
/// field is `Some` only when the person changed it, so a save never writes back the
/// name, slug or auto-add flag it loaded over a change made elsewhere since (the
/// server leaves an absent field as it is).
#[derive(Debug, Default, Clone, PartialEq)]
pub struct MenuChanges {
    pub name: Option<String>,
    pub slug: Option<String>,
    pub auto_add_pages: Option<bool>,
}

impl MenuChanges {
    /// Whether there is nothing to send.
    pub fn is_empty(&self) -> bool {
        self.name.is_none() && self.slug.is_none() && self.auto_add_pages.is_none()
    }
}

#[derive(Serialize)]
struct SaveItemsBody<'a> {
    /// The [`MenuDetail::rev`] the forest was edited from.
    rev: i64,
    items: &'a [MenuItemNode],
}

/// Why [`save_menu_items`] failed.
#[derive(Debug, Clone, PartialEq)]
pub enum SaveItemsError {
    /// 401 — the session is no longer valid; the caller should re-authenticate.
    Unauthorized,
    /// 409 on `rev` — the menu changed since the editor read it. Nothing was written.
    Stale,
    /// Anything else, with the server's message (or a fallback).
    Message(String),
}

/// Classify a failed items save from its HTTP `status` and parsed error body.
fn items_failure(status: u16, body: Option<ErrorBody>) -> SaveItemsError {
    if status == 401 {
        return SaveItemsError::Unauthorized;
    }
    let rejection = rejection_from(status, body);
    if status == 409 && rejection.field.as_deref() == Some("rev") {
        SaveItemsError::Stale
    } else {
        SaveItemsError::Message(rejection.message)
    }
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
            name: Some(name),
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

/// `PUT /admin/api/menus/{id}` — rename / re-slug a menu and set its "automatically add
/// new top-level pages" flag, sending only what `changes` changes. Answers the menu's
/// identity as it now stands.
pub async fn update_menu(id: u64, changes: &MenuChanges) -> Result<MenuRef, ApiError> {
    let built = Request::put(&format!("/admin/api/menus/{id}"))
        .credentials(RequestCredentials::SameOrigin)
        .json(&update_body(changes));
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

/// The `PUT /admin/api/menus/{id}` body for `changes`.
fn update_body(changes: &MenuChanges) -> MenuNameBody<'_> {
    MenuNameBody {
        name: changes.name.as_deref(),
        slug: changes.slug.as_deref(),
        auto_add_pages: changes.auto_add_pages,
    }
}

/// `PUT /admin/api/menus/{id}/items` — reconcile the whole item forest, edited from the
/// menu at revision `rev`; returns the reconciled [`MenuDetail`] (authoritative: every
/// new item carries its real id, and `rev` is the new revision). A menu that changed
/// since `rev` is [`SaveItemsError::Stale`], with nothing written.
pub async fn save_menu_items(
    id: u64,
    rev: i64,
    items: &[MenuItemNode],
) -> Result<MenuDetail, SaveItemsError> {
    let built = Request::put(&format!("/admin/api/menus/{id}/items"))
        .credentials(RequestCredentials::SameOrigin)
        .json(&SaveItemsBody { rev, items });
    let req = built.map_err(|e| SaveItemsError::Message(e.to_string()))?;
    let resp = req
        .send()
        .await
        .map_err(|_| SaveItemsError::Message(NETWORK_ERROR.to_owned()))?;
    if !resp.ok() {
        let status = resp.status();
        return Err(items_failure(status, resp.json::<ErrorBody>().await.ok()));
    }
    resp.json::<MenuDetail>()
        .await
        .map_err(|e| SaveItemsError::Message(e.to_string()))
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

#[cfg(test)]
mod tests {
    use super::*;

    fn error_body(json: &str) -> Option<ErrorBody> {
        Some(serde_json::from_str(json).expect("a valid error body"))
    }

    #[test]
    fn an_items_save_sends_the_rev_it_was_edited_from() {
        let items = [MenuItemNode {
            id: Some(3),
            client_id: "3".to_owned(),
            parent_client_id: None,
            label: "Home".to_owned(),
            target: LinkTarget::Custom {
                url: "/".to_owned(),
            },
            new_tab: false,
            resolved: None,
        }];
        let body = serde_json::to_value(SaveItemsBody {
            rev: 7,
            items: &items,
        })
        .unwrap();
        assert_eq!(body["rev"], 7);
        assert_eq!(body["items"][0]["id"], 3);
    }

    #[test]
    fn a_menu_detail_carries_its_rev() {
        let detail: MenuDetail = serde_json::from_str(r#"{"id":1,"rev":4,"items":[]}"#).unwrap();
        assert_eq!(detail.rev, 4);
    }

    #[test]
    fn a_409_on_rev_is_stale_and_other_failures_keep_their_message() {
        assert_eq!(
            items_failure(409, error_body(r#"{"error":"changed","field":"rev"}"#)),
            SaveItemsError::Stale
        );
        // A 409 about something else, or a 400 naming `rev`, is not the stale case.
        assert_eq!(
            items_failure(409, error_body(r#"{"error":"taken","field":"slug"}"#)),
            SaveItemsError::Message("taken".to_owned())
        );
        assert_eq!(
            items_failure(400, error_body(r#"{"error":"send rev","field":"rev"}"#)),
            SaveItemsError::Message("send rev".to_owned())
        );
        assert_eq!(items_failure(401, None), SaveItemsError::Unauthorized);
    }

    #[test]
    fn an_update_sends_only_what_changed() {
        let changes = MenuChanges {
            auto_add_pages: Some(true),
            ..MenuChanges::default()
        };
        assert_eq!(
            serde_json::to_value(update_body(&changes)).unwrap(),
            serde_json::json!({ "auto_add_pages": true })
        );
        let changes = MenuChanges {
            name: Some("Main".to_owned()),
            slug: Some("main".to_owned()),
            auto_add_pages: None,
        };
        assert_eq!(
            serde_json::to_value(update_body(&changes)).unwrap(),
            serde_json::json!({ "name": "Main", "slug": "main" })
        );
        assert!(MenuChanges::default().is_empty());
    }
}
