//! Nav-menu admin CRUD — the WordPress *Appearance → Menus* surface, backend half.
//!
//! A [`Menu`](ferropress_core::Menu) is a named container for an ordered, nestable
//! tree of [`MenuItem`](ferropress_core::MenuItem)s. Each item points at a typed
//! [`LinkTarget`] (a Post / Page / taxonomy Term / a custom URL) serialized as JSON
//! into the item's `target` `String` column. Which theme *location* a menu appears
//! in is a SEPARATE assignment ([`MenuLocation`](ferropress_core::MenuLocation),
//! wired in a later increment) — a menu carries no location itself.
//!
//! Every endpoint is gated on [`Capability::ManageMenus`] (Editor+). The item tree
//! is edited by a single **whole-tree PUT** (`/menus/{id}/items`): the client sends
//! the FULL desired forest and the server reconciles it (delete-absent, upsert-
//! present, set parent + contiguous `item_order` in one topological pass) under the
//! [`menu_lock`](crate::AppState::menu_lock). The desired-state shape makes the PUT
//! idempotent and safely re-submittable after a partial failure — rhypedb has no
//! multi-object transaction, so the N per-item writes are individually committed.
//!
//! Two invariants are enforced BEFORE any write: the submitted forest is validated
//! in memory (unique client ids, every parent present, no cycle, depth ≤
//! [`MAX_MENU_DEPTH`], count ≤ [`MAX_MENU_ITEMS`]); and every `Custom` URL passes
//! [`sanitize_href`]'s scheme allow-list (the write-time half of the two-layer XSS
//! guard — render-time autoescape is the other).

use std::collections::{HashMap, HashSet};

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};

use ferropress_core::LinkTarget;
use ferropress_core::error::CoreError;
use ferropress_core::query::{Compare, Edge, FilterSpec};
use ferropress_core::role::Capability;
use ferropress_core::status::Status;
use ferropress_core::value::{FieldMap, Object, ObjectId, TypeName, Value};
use ferropress_core::{
    MENU_ITEM_TYPE, MENU_LOCATION_TYPE, MENU_TYPE, PAGE_TYPE, POST_TYPE, TAXONOMY_TYPE,
};

use super::{AdminError, AdminJson, AuthedUser};
use crate::AppState;
use crate::fields::{i32_field, str_field};

/// The deepest a menu may nest (ancestor count; `MAX_MENU_DEPTH + 1` rendered levels). Kept at
/// or below the theme render cap [`ferropress_serve::MAX_NAV_DEPTH`] so the admin can NEVER save a
/// menu deeper than the public theme can render: the nav is composed live into a recursive
/// template macro bounded by the theme sandbox's recursion limit, and a menu past that bound would
/// 500 every page site-wide. Real nav menus are 2-3 levels, so this is still generous.
const MAX_MENU_DEPTH: usize = ferropress_serve::MAX_NAV_DEPTH - 1;

/// A hard cap on items per menu — a runaway/abusive submission guard.
const MAX_MENU_ITEMS: usize = 500;

// ---- DTOs -------------------------------------------------------------------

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
    pub name: String,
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
}

// ---- handlers ---------------------------------------------------------------

/// `GET /admin/api/menus` — every menu with its item count, name-sorted.
pub async fn list(
    State(state): State<AppState>,
    who: AuthedUser,
) -> Result<Json<Vec<MenuSummary>>, AdminError> {
    who.require(Capability::ManageMenus)?;

    let menus = state.store.scan(&TypeName::from(MENU_TYPE)).await?;
    // One batched traversal for every menu's item count (not a get_links per menu).
    let ids: Vec<ObjectId> = menus.iter().map(|m| m.id).collect();
    let items_per = state
        .store
        .get_links_many(&TypeName::from(MENU_TYPE), &ids, "items")
        .await?;
    let mut out: Vec<MenuSummary> = menus
        .iter()
        .zip(items_per)
        .map(|(m, item_ids)| MenuSummary {
            id: m.id.0,
            slug: str_field(m, "slug").unwrap_or_default(),
            name: str_field(m, "name").unwrap_or_default(),
            item_count: item_ids.len(),
        })
        .collect();
    out.sort_by(|a, b| a.name.cmp(&b.name).then(a.id.cmp(&b.id)));
    Ok(Json(out))
}

/// `GET /admin/api/menus/{id}` — one menu + its item forest, ready to edit.
pub async fn get_one(
    State(state): State<AppState>,
    who: AuthedUser,
    Path(id): Path<u64>,
) -> Result<Json<MenuDetail>, AdminError> {
    who.require(Capability::ManageMenus)?;
    Ok(Json(load_menu_detail(&state, id).await?))
}

/// Build the full [`MenuDetail`] for menu `id`: its identity + item forest (flat, in
/// `(item_order, id)` order) + each item's resolved-display sidecar. Shared by
/// [`get_one`] AND [`save_items`] so a load and a save-response are byte-identical —
/// the save is thus AUTHORITATIVE (the client re-seeds its editor from the PUT's 200,
/// learning every new item's real id in the same response, with no fallible second
/// GET that could otherwise leave `id: None` rows the next save would duplicate).
async fn load_menu_detail(state: &AppState, id: u64) -> Result<MenuDetail, AdminError> {
    let menu = state
        .store
        .get(&TypeName::from(MENU_TYPE), ObjectId(id))
        .await?;

    // Batch the item objects + their parent links (one get_many + one
    // get_links_many, not an N+1 per item).
    let item_ids = menu_item_ids(state, ObjectId(id)).await?;
    let objs = state
        .store
        .get_many(&TypeName::from(MENU_ITEM_TYPE), &item_ids)
        .await?;
    let by_id: HashMap<u64, Object> = objs.into_iter().map(|o| (o.id.0, o)).collect();
    let parents = state
        .store
        .get_links_many(&TypeName::from(MENU_ITEM_TYPE), &item_ids, "parent")
        .await?;

    // Sort by (item_order, id) so siblings-under-a-parent come out in display order
    // once the client groups on parent_client_id.
    let mut rows: Vec<(i32, u64, MenuItemNode)> = Vec::with_capacity(item_ids.len());
    for (iid, parent_ids) in item_ids.iter().zip(parents) {
        let Some(obj) = by_id.get(&iid.0) else {
            // get_many drops a missing id; an id from the live `items` inverse edge
            // should always resolve, so a gap is a transient store inconsistency.
            continue;
        };
        let Some(target) = target_from_field(obj) else {
            // Our writes are always valid JSON, so an unparseable target is external
            // / forward-compat corruption. FAIL LOUDLY — a silent skip here would let
            // the next whole-tree save (which omits what it never saw) delete the
            // item for good.
            return Err(internal(&format!(
                "menu item {} has an unparseable target; refusing to load the menu",
                iid.0
            )));
        };
        rows.push((
            i32_field(obj, "item_order"),
            iid.0,
            MenuItemNode {
                id: Some(iid.0),
                client_id: iid.0.to_string(),
                parent_client_id: parent_ids.into_iter().next().map(|p| p.0.to_string()),
                label: str_field(obj, "label").unwrap_or_default(),
                target,
                new_tab: item_new_tab(obj),
                resolved: None,
            },
        ));
    }
    rows.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)));
    let mut items: Vec<MenuItemNode> = rows.into_iter().map(|(_, _, n)| n).collect();

    // Resolve each item's target to a display title/href (see `resolve_item_displays`).
    resolve_item_displays(state, &mut items).await?;

    Ok(MenuDetail {
        id,
        slug: str_field(&menu, "slug").unwrap_or_default(),
        name: str_field(&menu, "name").unwrap_or_default(),
        auto_add_pages: menu_auto_add(&menu),
        items,
    })
}

/// Fill each item's [`ResolvedTarget`] display sidecar: the target's title (a Post/Page
/// title regardless of publish state, so the editor names a draft target) and its public
/// href (`Some` only when it currently resolves publicly). Two batched `get_many`s (all
/// referenced Post ids, all referenced Page ids); `Custom` items carry no sidecar (the
/// URL is in the target already). `Term` is resolved live from [`AppState::taxonomies`]
/// (no store round-trip — the same in-memory snapshot the public serve path reads); its
/// title and href come from the SAME two accessors [`ferropress_serve::TaxonomySet`]
/// exposes elsewhere (`term`/`archive_href`), so an admin-shown term name/href can never
/// drift from what a live nav render shows. A term id the current snapshot can't resolve
/// (deleted, or the narrow post-rename/pre-evict window) falls back to a "deleted"
/// placeholder, mirroring the Post/Page arms exactly — never an error.
async fn resolve_item_displays(
    state: &AppState,
    items: &mut [MenuItemNode],
) -> Result<(), AdminError> {
    let mut post_ids: Vec<ObjectId> = Vec::new();
    let mut page_ids: Vec<ObjectId> = Vec::new();
    for n in items.iter() {
        match &n.target {
            LinkTarget::Post { id } => post_ids.push(ObjectId(*id)),
            LinkTarget::Page { id } => page_ids.push(ObjectId(*id)),
            _ => {}
        }
    }
    let posts = fetch_display_map(state, POST_TYPE, &post_ids).await?;
    let pages = fetch_display_map(state, PAGE_TYPE, &page_ids).await?;
    let taxonomies = state.taxonomies.current();

    for n in items.iter_mut() {
        n.resolved = match &n.target {
            LinkTarget::Post { id } => {
                Some(posts.get(id).cloned().unwrap_or_else(|| ResolvedTarget {
                    title: format!("Post #{id} (deleted)"),
                    href: None,
                    taxonomy_label: None,
                }))
            }
            LinkTarget::Page { id } => {
                Some(pages.get(id).cloned().unwrap_or_else(|| ResolvedTarget {
                    title: format!("Page #{id} (deleted)"),
                    href: None,
                    taxonomy_label: None,
                }))
            }
            LinkTarget::Term { id } => Some(match taxonomies.term(*id) {
                Some(entry) => ResolvedTarget {
                    title: entry.name.clone(),
                    href: taxonomies.archive_href(*id),
                    taxonomy_label: taxonomies
                        .taxonomy(&entry.taxonomy_key)
                        .map(|t| t.label.clone()),
                },
                None => ResolvedTarget {
                    title: format!("Term #{id} (deleted)"),
                    href: None,
                    taxonomy_label: None,
                },
            }),
            // A Custom item's URL is its target; no sidecar needed.
            LinkTarget::Custom { .. } => None,
        };
    }
    Ok(())
}

/// Batch-fetch `type_name` objects by id, mapping each to its [`ResolvedTarget`]
/// display: `title` always, `href` only when the object is currently PUBLISHED —
/// derived via [`ferropress_serve::content_index::href_from_fields`], the SAME
/// function the compose path uses, so an admin-shown href can never drift from the
/// rendered one (empty-key → `None` included). A missing id simply has no entry (the
/// caller shows a "deleted" placeholder).
async fn fetch_display_map(
    state: &AppState,
    type_name: &str,
    ids: &[ObjectId],
) -> Result<HashMap<u64, ResolvedTarget>, AdminError> {
    if ids.is_empty() {
        return Ok(HashMap::new());
    }
    let objs = state
        .store
        .get_many(&TypeName::from(type_name), ids)
        .await?;
    let mut map = HashMap::with_capacity(objs.len());
    for obj in objs {
        let title = str_field(&obj, "title").unwrap_or_default();
        let href = if is_published(&obj) {
            ferropress_serve::content_index::href_from_fields(type_name, |f| str_field(&obj, f))
        } else {
            None
        };
        map.insert(
            obj.id.0,
            ResolvedTarget {
                title,
                href,
                taxonomy_label: None,
            },
        );
    }
    Ok(map)
}

/// Whether an object's `status` scalar is exactly `"published"` (mirrors the serve
/// read path's publish gate).
fn is_published(obj: &Object) -> bool {
    matches!(obj.get("status"), Some(Value::String(s)) if s == Status::Published.as_str())
}

/// `POST /admin/api/menus` — create a menu (empty; items are added via the item PUT).
pub async fn create(
    State(state): State<AppState>,
    who: AuthedUser,
    AdminJson(body): AdminJson<CreateMenuRequest>,
) -> Result<Json<MenuRef>, AdminError> {
    who.require(Capability::ManageMenus)?;

    let name = body.name.trim().to_owned();
    if name.is_empty() {
        return Err(AdminError::BadRequest("a menu needs a name".to_owned()));
    }
    let slug = resolve_slug(body.slug.as_deref(), &name)?;

    // Serialize the uniqueness pre-check + create so two creates can't both pass it.
    let _guard = state.menu_lock.lock().await;
    if menu_slug_taken(&state, &slug, None).await? {
        return Err(AdminError::Conflict(format!(
            "a menu with the slug {slug:?} already exists"
        )));
    }

    let mut fields: FieldMap = FieldMap::new();
    fields.insert("slug".to_owned(), Value::String(slug.clone()));
    fields.insert("name".to_owned(), Value::String(name.clone()));
    fields.insert("meta".to_owned(), Value::Json(serde_json::json!({})));
    let id = state
        .store
        .create(&TypeName::from(MENU_TYPE), fields)
        .await?;

    Ok(Json(MenuRef {
        id: id.0,
        slug,
        name,
    }))
}

/// `PUT /admin/api/menus/{id}` — rename a menu (and optionally re-slug it).
pub async fn update(
    State(state): State<AppState>,
    who: AuthedUser,
    Path(id): Path<u64>,
    AdminJson(body): AdminJson<UpdateMenuRequest>,
) -> Result<Json<MenuRef>, AdminError> {
    who.require(Capability::ManageMenus)?;

    let name = body.name.trim().to_owned();
    if name.is_empty() {
        return Err(AdminError::BadRequest("a menu needs a name".to_owned()));
    }

    let _guard = state.menu_lock.lock().await;
    let current = state
        .store
        .get(&TypeName::from(MENU_TYPE), ObjectId(id))
        .await?;
    let slug = match body
        .slug
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(s) => super::content_ops::validate_slug(s)?,
        None => str_field(&current, "slug").unwrap_or_default(),
    };
    if menu_slug_taken(&state, &slug, Some(ObjectId(id))).await? {
        return Err(AdminError::Conflict(format!(
            "a menu with the slug {slug:?} already exists"
        )));
    }

    let mut patch: FieldMap = FieldMap::new();
    patch.insert("slug".to_owned(), Value::String(slug.clone()));
    patch.insert("name".to_owned(), Value::String(name.clone()));
    // Persist the auto-add flag when the request carries it. `meta` is one Value::Json field and
    // `store.update` patches at field granularity, so read-modify-write the CURRENT meta (like
    // `touch_menu`) — writing it from scratch would destroy `_rev` and any other keys.
    if let Some(flag) = body.auto_add_pages {
        let mut meta = match current.get("meta") {
            Some(Value::Json(j)) if j.is_object() => j.clone(),
            _ => serde_json::json!({}),
        };
        meta.as_object_mut()
            .expect("meta is an object by construction above")
            .insert("auto_add_pages".to_owned(), serde_json::Value::Bool(flag));
        patch.insert("meta".to_owned(), Value::Json(meta));
    }
    state
        .store
        .update(&TypeName::from(MENU_TYPE), ObjectId(id), patch)
        .await?;

    Ok(Json(MenuRef { id, slug, name }))
}

/// `DELETE /admin/api/menus/{id}` — delete a menu; the SDL cascade removes its items
/// (and their descendants) and any [`MenuLocation`](ferropress_core::MenuLocation)
/// assignment pointing at it.
pub async fn delete(
    State(state): State<AppState>,
    who: AuthedUser,
    Path(id): Path<u64>,
) -> Result<StatusCode, AdminError> {
    who.require(Capability::ManageMenus)?;
    // Under menu_lock so the SDL cascade (menu → its items) can't race a concurrent
    // whole-tree save into orphaned MenuItems — save_items holds the same lock and
    // re-checks the menu's existence under it.
    let _guard = state.menu_lock.lock().await;
    // 404 (not 204) for a menu that never existed.
    state
        .store
        .get(&TypeName::from(MENU_TYPE), ObjectId(id))
        .await?;
    state
        .store
        .delete(&TypeName::from(MENU_TYPE), ObjectId(id))
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// `PUT /admin/api/menus/{id}/items` — reconcile the menu's item tree to the FULL
/// desired forest in the body. See the module docs for the reconcile contract.
pub async fn save_items(
    State(state): State<AppState>,
    who: AuthedUser,
    Path(id): Path<u64>,
    AdminJson(body): AdminJson<SaveItemsRequest>,
) -> Result<Json<MenuDetail>, AdminError> {
    who.require(Capability::ManageMenus)?;

    // Validate the whole forest in memory BEFORE any lock/write (all-or-nothing intent).
    validate_forest(&body.items)?;

    let _guard = state.menu_lock.lock().await;

    // Existence check UNDER the lock (404 otherwise), serialized against delete() so
    // this can't link items into a menu being concurrently removed. Keep the object so we
    // can bump its `meta._rev` at the end (see `touch_menu`).
    let menu = state
        .store
        .get(&TypeName::from(MENU_TYPE), ObjectId(id))
        .await?;

    // The menu's current items — the deletion baseline + the ownership allow-list.
    let existing = menu_item_ids(&state, ObjectId(id)).await?;
    let existing_set: HashSet<u64> = existing.iter().map(|o| o.0).collect();

    // Every node that claims an id must claim one of THIS menu's items (no adopting
    // another menu's item, no resurrecting a stale id), and no id twice.
    let mut claimed: HashSet<u64> = HashSet::new();
    for n in &body.items {
        if let Some(nid) = n.id {
            if !existing_set.contains(&nid) {
                return Err(AdminError::BadRequest(format!(
                    "menu item {nid} does not belong to this menu"
                )));
            }
            if !claimed.insert(nid) {
                return Err(AdminError::BadRequest(format!(
                    "menu item {nid} is listed twice"
                )));
            }
        }
    }

    let ordered = topo_order(&body.items)?;
    let ordinals = sibling_ordinals(&body.items);

    // Reconcile order is UPSERT-then-DELETE, deliberately. rhypedb has no multi-object
    // transaction, so a fault partway through can't be rolled back; upserting first
    // means a partial failure leaves a SUPERSET of the desired items (extra rows a
    // re-submit of this idempotent desired-state PUT reconciles away) rather than a
    // subset (lost items). Deleting removed items only AFTER every kept child has been
    // repointed also means a removed parent's cascade can never take a surviving child.
    // Upsert every desired node parents-first, mapping client_id -> ObjectId so a new
    // child resolves its (possibly new) parent. Kept ids accumulate for the delete pass.
    let mut resolved: HashMap<&str, ObjectId> = HashMap::new();
    let mut kept: HashSet<u64> = HashSet::new();
    for n in &ordered {
        let parent_oid: Option<ObjectId> = match n.parent_client_id.as_deref() {
            Some(pc) => Some(*resolved.get(pc).ok_or_else(|| {
                internal("topological order violated: a child preceded its parent")
            })?),
            None => None,
        };
        let order = ordinals.get(n.client_id.as_str()).copied().unwrap_or(0);
        let target_val = target_to_value(&n.target)?;
        let meta_val = Value::Json(serde_json::json!({ "new_tab": n.new_tab }));

        let oid = match n.id {
            Some(nid) => {
                let mut patch: FieldMap = FieldMap::new();
                patch.insert("label".to_owned(), Value::String(n.label.clone()));
                patch.insert("item_order".to_owned(), Value::I32(order));
                patch.insert("target".to_owned(), target_val);
                patch.insert("meta".to_owned(), meta_val);
                state
                    .store
                    .update(&TypeName::from(MENU_ITEM_TYPE), ObjectId(nid), patch)
                    .await?;
                super::reconcile_to_one(&state.store, &item_parent_edge(ObjectId(nid)), parent_oid)
                    .await?;
                kept.insert(nid);
                ObjectId(nid)
            }
            None => {
                let mut fields: FieldMap = FieldMap::new();
                fields.insert("label".to_owned(), Value::String(n.label.clone()));
                fields.insert("item_order".to_owned(), Value::I32(order));
                fields.insert("target".to_owned(), target_val);
                fields.insert("meta".to_owned(), meta_val);
                let new_id = state
                    .store
                    .create(&TypeName::from(MENU_ITEM_TYPE), fields)
                    .await?;
                // Link the menu; on failure delete the orphan we just made.
                if let Err(e) = state
                    .store
                    .link(&menu_edge(new_id), ObjectId(id), FieldMap::new())
                    .await
                {
                    let _ = state
                        .store
                        .delete(&TypeName::from(MENU_ITEM_TYPE), new_id)
                        .await;
                    return Err(e.into());
                }
                if let Some(p) = parent_oid
                    && let Err(e) = state
                        .store
                        .link(&item_parent_edge(new_id), p, FieldMap::new())
                        .await
                {
                    let _ = state
                        .store
                        .delete(&TypeName::from(MENU_ITEM_TYPE), new_id)
                        .await;
                    return Err(e.into());
                }
                new_id
            }
        };
        resolved.insert(n.client_id.as_str(), oid);
    }

    // Delete every existing item the desired forest dropped. A cascade (deleting a
    // removed parent) may have already taken some, so a NotFound is tolerated.
    for old in existing {
        if !kept.contains(&old.0) {
            match state
                .store
                .delete(&TypeName::from(MENU_ITEM_TYPE), old)
                .await
            {
                Ok(()) => {}
                Err(CoreError::NotFound { .. }) => {}
                Err(e) => return Err(e.into()),
            }
        }
    }

    // Bump the menu's `meta._rev` LAST — a reliable `Menu` Update ChangeEvent that fires
    // AFTER every (eventless) item `link`/`unlink` above has committed. rhypedb's link/unlink
    // emit no change event, so the serve regen loop's menu reload keys off object create/
    // update/delete events; the individual item creates fire BEFORE their `link` to this menu
    // commits, so a reload racing those creates could observe a partial forest with no trailing
    // event to correct it. This touch guarantees a final event once the tree is fully linked,
    // so the live `MenuHandle` always converges on the settled state.
    touch_menu(&state, &menu).await?;

    // Return the reconciled menu (identity + freshly-numbered item forest + resolved
    // display) as the AUTHORITATIVE save result: the client re-seeds its editor from
    // THIS response — every just-created item now carries its real id — so there is no
    // second, fallible GET whose failure could leave `id: None` rows a later save would
    // duplicate. `resolved` is dropped from the map by the `save_items` reconcile above;
    // rebuild the full detail (this also settles the just-bumped `_rev`).
    Ok(Json(load_menu_detail(&state, id).await?))
}

// ---- link-candidate picker --------------------------------------------------

/// The default number of Post candidates returned when no `limit` is given.
const LINK_CANDIDATE_DEFAULT_LIMIT: usize = 50;
/// The hard ceiling on Post candidates per request (a runaway-payload guard).
const LINK_CANDIDATE_MAX_LIMIT: usize = 200;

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

/// `GET /admin/api/menus/link-candidates` — the PUBLISHED Post + Page targets for the
/// "add item" picker, never drafts. Published-only BY CONSTRUCTION (an unpublished
/// target resolves to nothing at compose, so offering it would only add an item that
/// never renders) — which also means it leaks no draft slug to a role with only
/// `ManageMenus` (must-fix #12). Custom URLs cover linking anything else.
pub async fn link_candidates(
    State(state): State<AppState>,
    who: AuthedUser,
    Query(query): Query<LinkCandidateQuery>,
) -> Result<Json<LinkCandidatesResponse>, AdminError> {
    who.require(Capability::ManageMenus)?;

    let needle = query
        .q
        .as_deref()
        .map(|s| s.trim().to_lowercase())
        .filter(|s| !s.is_empty());

    // Pages: return them all (few, and the hierarchy matters for choosing).
    let mut pages = collect_candidates(&state, PAGE_TYPE, "page", needle.as_deref()).await?;
    pages.sort_by_key(candidate_key);

    // Posts: potentially unbounded → search-filter, then cap.
    let mut posts = collect_candidates(&state, POST_TYPE, "post", needle.as_deref()).await?;
    posts.sort_by_key(candidate_key);
    let limit = query
        .limit
        .unwrap_or(LINK_CANDIDATE_DEFAULT_LIMIT)
        .clamp(1, LINK_CANDIDATE_MAX_LIMIT);
    let posts_truncated = posts.len() > limit;
    posts.truncate(limit);

    // Terms: every live term across every taxonomy (few, like Pages — return them all).
    let terms = collect_term_candidates(&state, needle.as_deref()).await?;

    Ok(Json(LinkCandidatesResponse {
        pages,
        posts,
        posts_truncated,
        terms,
    }))
}

/// A deterministic sort key for a candidate (case-folded title, then id) so the order
/// is stable across requests (a bare title sort would tie-break unpredictably).
fn candidate_key(c: &LinkCandidate) -> (String, u64) {
    (c.title.to_lowercase(), c.id)
}

/// Scan `type_name`, keep every PUBLISHED row with a resolvable href, project it to a
/// [`LinkCandidate`], and (when `needle` is set) keep only those whose title or href
/// contains it (case-insensitive). Href derivation reuses the serve
/// [`href_from_fields`](ferropress_serve::content_index::href_from_fields) so the
/// picker's hrefs match exactly what compose renders (an empty-slug row → no href →
/// skipped, same as the index).
async fn collect_candidates(
    state: &AppState,
    type_name: &str,
    kind: &'static str,
    needle: Option<&str>,
) -> Result<Vec<LinkCandidate>, AdminError> {
    let mut out = Vec::new();
    for obj in state.store.scan(&TypeName::from(type_name)).await? {
        if !is_published(&obj) {
            continue;
        }
        let Some(href) =
            ferropress_serve::content_index::href_from_fields(type_name, |f| str_field(&obj, f))
        else {
            continue;
        };
        let title = str_field(&obj, "title").unwrap_or_default();
        if let Some(n) = needle
            && !title.to_lowercase().contains(n)
            && !href.to_lowercase().contains(n)
        {
            continue;
        }
        out.push(LinkCandidate {
            kind,
            id: obj.id.0,
            title,
            href,
            taxonomy: None,
            depth: None,
        });
    }
    Ok(out)
}

/// Every LIVE term across every taxonomy, flat-with-depth PER taxonomy — the SAME
/// DFS/name-asc ordering + depth [`super::terms::flatten_tree`] gives the Terms admin
/// list, so the picker's indentation agrees with it. `needle`-filtered on name or href
/// (matching Pages/Posts). `href` is resolved from the LIVE [`AppState::taxonomies`]
/// snapshot — the ONE source [`resolve_item_displays`] also reads, so a picked term's
/// link can never drift from what a saved menu item later shows. A term the snapshot
/// can't yet resolve (the narrow window between a create and the taxonomy handle's
/// reload) is skipped rather than offered with a placeholder href — mirroring
/// `collect_candidates`'s own "no resolvable href → not a candidate" rule for
/// Pages/Posts, since offering it would only add a dead link.
///
/// Deliberately NOT flattened through [`candidate_key`] (case-folded title, then id):
/// that sort would scramble parent/child adjacency, making the `depth` field actively
/// misleading (a child sorted above its own parent). Taxonomies are iterated key-sorted
/// (the same determinism `list_taxonomies` gives — the store scan itself has no
/// guaranteed order) with each one's own rows in DFS/depth order; `candidate_key`
/// stays what `pages`/`posts` sort by, matching their own (non-hierarchical) shape.
async fn collect_term_candidates(
    state: &AppState,
    needle: Option<&str>,
) -> Result<Vec<LinkCandidate>, AdminError> {
    let taxonomies = state.taxonomies.current();
    let mut tax_objs = state.store.scan(&TypeName::from(TAXONOMY_TYPE)).await?;
    tax_objs.sort_by(|a, b| {
        str_field(a, "key")
            .unwrap_or_default()
            .cmp(&str_field(b, "key").unwrap_or_default())
    });

    let mut out = Vec::new();
    for tax_obj in &tax_objs {
        let key = str_field(tax_obj, "key").unwrap_or_default();
        if key.is_empty() {
            continue;
        }
        let rows = super::terms::load_term_rows(state, tax_obj.id).await?;
        for (id, depth) in super::terms::flatten_tree(&rows) {
            let Some(href) = taxonomies.archive_href(id) else {
                continue;
            };
            let row = &rows[&id];
            if let Some(n) = needle
                && !row.name.to_lowercase().contains(n)
                && !href.to_lowercase().contains(n)
            {
                continue;
            }
            out.push(LinkCandidate {
                kind: "term",
                id,
                title: row.name.clone(),
                href,
                taxonomy: Some(key.clone()),
                depth: Some(depth as u32),
            });
        }
    }
    Ok(out)
}

// ---- location assignment ----------------------------------------------------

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

/// `GET /admin/api/menus/locations` — every location the ACTIVE theme declares, joined with
/// its current menu binding (plus any stranded assignment so it can be cleared). Feeds the
/// admin's location-assignment UI.
pub async fn locations(
    State(state): State<AppState>,
    who: AuthedUser,
) -> Result<Json<Vec<MenuLocationRow>>, AdminError> {
    who.require(Capability::ManageMenus)?;

    // The declared locations come from the live theme (matches what actually renders).
    let declared = state.theme.locations();
    // Current assignments: (location -> menu id), batched (no per-row link read).
    let assigned = load_location_assignments(&state).await?;

    // One batched fetch of every assigned menu, for its slug + name.
    let menu_ids: Vec<ObjectId> = assigned.values().copied().collect();
    let menu_objs = state
        .store
        .get_many(&TypeName::from(MENU_TYPE), &menu_ids)
        .await?;
    let menu_by_id: HashMap<u64, Object> = menu_objs.into_iter().map(|o| (o.id.0, o)).collect();
    let menu_ref = |oid: ObjectId| -> Option<MenuRef> {
        menu_by_id.get(&oid.0).map(|m| MenuRef {
            id: oid.0,
            slug: str_field(m, "slug").unwrap_or_default(),
            name: str_field(m, "name").unwrap_or_default(),
        })
    };

    let declared_keys: HashSet<&str> = declared.iter().map(|(k, _)| k.as_str()).collect();
    let mut rows: Vec<MenuLocationRow> = declared
        .iter()
        .map(|(key, label)| MenuLocationRow {
            location: key.clone(),
            label: label.clone(),
            menu: assigned.get(key).copied().and_then(menu_ref),
            declared: true,
        })
        .collect();
    // Stranded assignments (assigned but the current theme doesn't declare them).
    let mut stranded: Vec<(&String, &ObjectId)> = assigned
        .iter()
        .filter(|(loc, _)| !declared_keys.contains(loc.as_str()))
        .collect();
    stranded.sort_by(|a, b| a.0.cmp(b.0));
    for (loc, oid) in stranded {
        rows.push(MenuLocationRow {
            location: loc.clone(),
            label: loc.clone(),
            menu: menu_ref(*oid),
            declared: false,
        });
    }
    Ok(Json(rows))
}

/// `PUT /admin/api/menus/locations/{location}` — bind `location` to a menu (`menu_id`), or
/// clear it (`menu_id` null/absent). One menu per location: `MenuLocation.location` is
/// `@unique`, so this upserts the single row (create-then-link on first bind, reconcile its
/// `menu` link on a rebind) under [`menu_lock`](crate::AppState::menu_lock).
pub async fn assign_location(
    State(state): State<AppState>,
    who: AuthedUser,
    Path(location): Path<String>,
    AdminJson(body): AdminJson<AssignLocationRequest>,
) -> Result<Json<AssignLocationResponse>, AdminError> {
    who.require(Capability::ManageMenus)?;

    let location = location.trim().to_owned();
    if location.is_empty() {
        return Err(AdminError::BadRequest(
            "a location key is required".to_owned(),
        ));
    }

    // Serialize against the whole-tree save + delete (they share this lock) so a bind can't
    // race a concurrent menu delete into a dangling assignment.
    let _guard = state.menu_lock.lock().await;
    let existing = find_location_row(&state, &location).await?;

    match body.menu_id {
        Some(menu_id) => {
            // The bound menu must exist (404 otherwise) — never assign a location to a ghost.
            let menu = state
                .store
                .get(&TypeName::from(MENU_TYPE), ObjectId(menu_id))
                .await?;
            let menu_oid = ObjectId(menu_id);
            match existing {
                Some(row_id) => {
                    super::reconcile_to_one(
                        &state.store,
                        &menu_location_edge(row_id),
                        Some(menu_oid),
                    )
                    .await?;
                }
                None => {
                    let mut fields = FieldMap::new();
                    fields.insert("location".to_owned(), Value::String(location.clone()));
                    let row_id = state
                        .store
                        .create(&TypeName::from(MENU_LOCATION_TYPE), fields)
                        .await?;
                    // Link the menu; on failure delete the orphan row we just made.
                    if let Err(e) = state
                        .store
                        .link(&menu_location_edge(row_id), menu_oid, FieldMap::new())
                        .await
                    {
                        let _ = state
                            .store
                            .delete(&TypeName::from(MENU_LOCATION_TYPE), row_id)
                            .await;
                        return Err(e.into());
                    }
                }
            }
            // A location binding is a `MenuLocation.menu` LINK, which emits no change event
            // (rhypedb link/unlink are eventless), so a REBIND (reconcile_to_one = link+unlink,
            // no object create/update/delete at all) would leave the serve regen loop's menu
            // reload untriggered and the public nav stale on the OLD menu; a FIRST bind's create
            // event also races the subsequent link. Bump the bound menu's `meta._rev` AFTER the
            // link so a reliable `Menu` Update event fires once the binding is committed, forcing
            // a settled reload. (A clear, below, deletes the row — which DOES emit — so it needs
            // no touch.)
            touch_menu(&state, &menu).await?;
            Ok(Json(AssignLocationResponse {
                location,
                menu: Some(MenuRef {
                    id: menu_id,
                    slug: str_field(&menu, "slug").unwrap_or_default(),
                    name: str_field(&menu, "name").unwrap_or_default(),
                }),
            }))
        }
        None => {
            // Clear: drop the assignment row if one exists (idempotent otherwise).
            if let Some(row_id) = existing {
                state
                    .store
                    .delete(&TypeName::from(MENU_LOCATION_TYPE), row_id)
                    .await?;
            }
            Ok(Json(AssignLocationResponse {
                location,
                menu: None,
            }))
        }
    }
}

/// Bump a menu's `meta._rev` counter and persist it — a deliberate `Menu` Update that emits
/// a ChangeEvent the serve regen loop reloads the live `MenuHandle` on.
///
/// This exists because rhypedb `link`/`unlink` are EVENTLESS: the item↔menu and location↔menu
/// relationships are edges, so a save that only re-links (a location rebind) or whose final
/// mutation is a bare `link` (a pure item append) produces no trailing change event, and the
/// feed-driven reload — which is what keeps the invariant "a menu edit is reflected live" — would
/// never fire (or would fire on a create that races its own link). Writing a genuinely-new
/// `meta._rev` (monotonic, so the value always changes and the update always publishes) after all
/// link work is committed guarantees exactly one settling event. `meta` is otherwise untouched, so
/// this composes with any future flags stored there. Must be called UNDER `menu_lock`, last.
async fn touch_menu(state: &AppState, menu: &Object) -> Result<(), AdminError> {
    // Guarantee an object so `_rev` always has a home (a legacy/corrupt non-object meta is
    // reset to a fresh object rather than erroring — the revision touch must never fail a save).
    let mut meta = match menu.get("meta") {
        Some(Value::Json(j)) if j.is_object() => j.clone(),
        _ => serde_json::json!({}),
    };
    let rev = meta
        .get("_rev")
        .and_then(serde_json::Value::as_i64)
        .unwrap_or(0)
        + 1;
    meta.as_object_mut()
        .expect("meta is an object by construction above")
        .insert("_rev".to_owned(), serde_json::Value::from(rev));
    let mut patch = FieldMap::new();
    patch.insert("meta".to_owned(), Value::Json(meta));
    state
        .store
        .update(&TypeName::from(MENU_TYPE), menu.id, patch)
        .await?;
    Ok(())
}

/// Whether a menu carries the `auto_add_pages` flag (WP's "Automatically add new top-level
/// pages"). Reads `Menu.meta.auto_add_pages`; any absent/non-object meta → `false`.
fn menu_auto_add(menu: &Object) -> bool {
    match menu.get("meta") {
        Some(Value::Json(j)) => j
            .get("auto_add_pages")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false),
        _ => false,
    }
}

/// Append a Page-target [`MenuItem`] to `menu`'s top level (the auto-add-new-pages hook).
/// IDEMPOTENT: if the menu already targets `page_id` this is a no-op, so a re-publish or
/// re-parent can't add a duplicate. Mirrors `save_items`' create+link discipline — a failed
/// `link` DELETES the just-created orphan (an unlinked `MenuItem` is invisible to
/// `menu_item_ids`, never rendered, and never reclaimed) — and a successful append ends with
/// `touch_menu` so the live `MenuHandle` reloads (rhypedb `link` emits no change event).
/// `item_order` is one past the current max (the next whole-tree save renumbers contiguously).
/// The caller holds `menu_lock`.
async fn append_page_item(
    state: &AppState,
    menu: &Object,
    page_id: u64,
    label: &str,
) -> Result<(), AdminError> {
    let menu_id = menu.id;
    let existing = menu_item_ids(state, menu_id).await?;
    let objs = state
        .store
        .get_many(&TypeName::from(MENU_ITEM_TYPE), &existing)
        .await?;
    // Dup-guard + max `item_order` in a single pass over the current items.
    let mut max_order: Option<i32> = None;
    for o in &objs {
        if let Some(LinkTarget::Page { id }) = target_from_field(o)
            && id == page_id
        {
            return Ok(()); // already present — idempotent
        }
        let order = i32_field(o, "item_order");
        max_order = Some(max_order.map_or(order, |m| m.max(order)));
    }
    let next_order = max_order.map_or(0, |m| m + 1);

    let mut fields = FieldMap::new();
    fields.insert("label".to_owned(), Value::String(label.to_owned()));
    fields.insert("item_order".to_owned(), Value::I32(next_order));
    fields.insert(
        "target".to_owned(),
        target_to_value(&LinkTarget::Page { id: page_id })?,
    );
    fields.insert(
        "meta".to_owned(),
        Value::Json(serde_json::json!({ "new_tab": false })),
    );
    let new_id = state
        .store
        .create(&TypeName::from(MENU_ITEM_TYPE), fields)
        .await?;
    // Link the item to the menu; on failure delete the orphan we just made (as `save_items` does).
    if let Err(e) = state
        .store
        .link(&menu_edge(new_id), menu_id, FieldMap::new())
        .await
    {
        let _ = state
            .store
            .delete(&TypeName::from(MENU_ITEM_TYPE), new_id)
            .await;
        return Err(e.into());
    }
    touch_menu(state, menu).await?;
    Ok(())
}

/// Append a newly-published TOP-LEVEL page to every menu flagged `auto_add_pages` — WordPress's
/// "Automatically add new top-level pages to this menu" behavior. Called SYNCHRONOUSLY from the
/// page create/publish path (NEVER the regen loop), AFTER any `hierarchy_lock` is released: it
/// acquires `menu_lock` itself, so nesting it under `hierarchy_lock` would establish a
/// hierarchy→menu lock ordering the rest of the code deliberately avoids. Best-effort +
/// per-menu isolated: a failure for one menu is logged and neither aborts the page write nor the
/// other menus (a page create/save is `EditOwnContent`; auto-add is a `ManageMenus` convenience
/// that must never fail the author's save).
pub(crate) async fn auto_add_top_level_page(state: &AppState, page_id: u64, title: &str) {
    let _guard = state.menu_lock.lock().await;
    let menus = match state.store.scan(&TypeName::from(MENU_TYPE)).await {
        Ok(m) => m,
        Err(e) => {
            tracing::warn!(page_id, error = %e, "auto-add: scanning menus");
            return;
        }
    };
    for menu in menus {
        if !menu_auto_add(&menu) {
            continue;
        }
        if let Err(e) = append_page_item(state, &menu, page_id, title).await {
            tracing::warn!(page_id, menu_id = menu.id.0, error = ?e, "auto-add: appending page to menu");
        }
    }
}

/// The `MenuLocation.menu` to-one edge for a location row.
fn menu_location_edge(row_id: ObjectId) -> Edge {
    Edge {
        type_name: TypeName::from(MENU_LOCATION_TYPE),
        id: row_id,
        field: "menu".to_owned(),
    }
}

/// The current `location -> bound menu id` assignments, batched (one scan + one
/// `get_links_many`, no per-row link read). A row bound to no menu is skipped.
async fn load_location_assignments(
    state: &AppState,
) -> Result<HashMap<String, ObjectId>, AdminError> {
    let rows = state
        .store
        .scan(&TypeName::from(MENU_LOCATION_TYPE))
        .await?;
    let ids: Vec<ObjectId> = rows.iter().map(|r| r.id).collect();
    let menu_links = state
        .store
        .get_links_many(&TypeName::from(MENU_LOCATION_TYPE), &ids, "menu")
        .await?;
    let mut out = HashMap::new();
    for (row, menus) in rows.iter().zip(menu_links) {
        let Some(location) = str_field(row, "location").filter(|s| !s.is_empty()) else {
            continue;
        };
        if let Some(menu_id) = menus.into_iter().next() {
            // `location` is @unique, so a duplicate is impossible; last-wins is harmless.
            out.insert(location, menu_id);
        }
    }
    Ok(out)
}

/// The `MenuLocation` row id bound to `location`, if any (`location` is `@unique`, so ≤1).
async fn find_location_row(
    state: &AppState,
    location: &str,
) -> Result<Option<ObjectId>, AdminError> {
    let rows = state
        .store
        .filter(FilterSpec {
            type_name: TypeName::from(MENU_LOCATION_TYPE),
            field: "location".to_owned(),
            op: Compare::Eq,
            value: Value::String(location.to_owned()),
            limit: Some(2),
        })
        .await?;
    Ok(rows.into_iter().next().map(|o| o.id))
}

// ---- forest validation (pure, pre-write) ------------------------------------

/// Validate the submitted forest in memory: unique non-empty client ids, every
/// `parent_client_id` present in the payload, no cycle, depth ≤ [`MAX_MENU_DEPTH`],
/// count ≤ [`MAX_MENU_ITEMS`], and every `Custom` URL allow-listed. A pure check so
/// the whole PUT aborts before touching the store.
fn validate_forest(items: &[MenuItemNode]) -> Result<(), AdminError> {
    if items.len() > MAX_MENU_ITEMS {
        return Err(AdminError::BadRequest(format!(
            "a menu may hold at most {MAX_MENU_ITEMS} items"
        )));
    }

    let mut index: HashMap<&str, &MenuItemNode> = HashMap::with_capacity(items.len());
    for n in items {
        if n.client_id.trim().is_empty() {
            return Err(AdminError::BadRequest(
                "a menu item is missing its client_id".to_owned(),
            ));
        }
        if index.insert(n.client_id.as_str(), n).is_some() {
            return Err(AdminError::BadRequest(format!(
                "duplicate menu-item client_id {:?}",
                n.client_id
            )));
        }
    }

    // Walk each node's ancestor chain: every parent must exist, no cycle, bounded depth.
    for n in items {
        let mut depth = 0usize;
        let mut seen: HashSet<&str> = HashSet::new();
        seen.insert(n.client_id.as_str());
        let mut cur = n.parent_client_id.as_deref();
        while let Some(pc) = cur {
            if !seen.insert(pc) {
                return Err(AdminError::BadRequest(
                    "menu items form a parent cycle".to_owned(),
                ));
            }
            let parent = index.get(pc).ok_or_else(|| {
                AdminError::BadRequest(format!(
                    "menu item {:?} references a missing parent {:?}",
                    n.client_id, pc
                ))
            })?;
            depth += 1;
            if depth > MAX_MENU_DEPTH {
                return Err(AdminError::BadRequest(format!(
                    "menu nesting exceeds the maximum depth of {MAX_MENU_DEPTH}"
                )));
            }
            cur = parent.parent_client_id.as_deref();
        }
    }

    // Custom URLs must pass the scheme allow-list (reject before any write).
    for n in items {
        if let LinkTarget::Custom { url } = &n.target {
            sanitize_href(url)?;
        }
    }

    Ok(())
}

/// Order the flat forest parents-before-children (a stable topological sort that
/// preserves payload order within each ready wave). The forest is pre-validated
/// (acyclic, all parents present), so this always terminates; the no-progress guard
/// is defensive only.
fn topo_order(items: &[MenuItemNode]) -> Result<Vec<&MenuItemNode>, AdminError> {
    let mut out: Vec<&MenuItemNode> = Vec::with_capacity(items.len());
    let mut placed: HashSet<&str> = HashSet::new();
    let mut remaining: Vec<&MenuItemNode> = items.iter().collect();
    while !remaining.is_empty() {
        let before = remaining.len();
        remaining.retain(|n| {
            let ready = match n.parent_client_id.as_deref() {
                None => true,
                Some(pc) => placed.contains(pc),
            };
            if ready {
                out.push(*n);
                placed.insert(n.client_id.as_str());
            }
            !ready
        });
        if remaining.len() == before {
            return Err(internal(
                "menu forest could not be ordered (unexpected cycle)",
            ));
        }
    }
    Ok(out)
}

/// Assign each node its ordinal within its `parent_client_id` sibling group, in
/// payload order (contiguous `0..n` per group).
fn sibling_ordinals(items: &[MenuItemNode]) -> HashMap<String, i32> {
    let mut counters: HashMap<Option<&str>, i32> = HashMap::new();
    let mut out: HashMap<String, i32> = HashMap::with_capacity(items.len());
    for n in items {
        let counter = counters.entry(n.parent_client_id.as_deref()).or_insert(0);
        out.insert(n.client_id.clone(), *counter);
        *counter += 1;
    }
    out
}

// ---- link + field helpers ---------------------------------------------------

fn menu_edge(item_id: ObjectId) -> Edge {
    Edge {
        type_name: TypeName::from(MENU_ITEM_TYPE),
        id: item_id,
        field: "menu".to_owned(),
    }
}

fn item_parent_edge(item_id: ObjectId) -> Edge {
    Edge {
        type_name: TypeName::from(MENU_ITEM_TYPE),
        id: item_id,
        field: "parent".to_owned(),
    }
}

/// The ids of every item belonging to `menu_id` (via the `items` inverse edge).
async fn menu_item_ids(state: &AppState, menu_id: ObjectId) -> Result<Vec<ObjectId>, AdminError> {
    let edge = Edge {
        type_name: TypeName::from(MENU_TYPE),
        id: menu_id,
        field: "items".to_owned(),
    };
    Ok(state
        .store
        .get_links(&edge)
        .await?
        .into_iter()
        .map(|(id, _)| id)
        .collect())
}

/// Whether any OTHER menu already holds `slug` (`exclude` is the caller's own id on
/// an update). `Menu.slug` is `@unique`, but the app pre-checks it — the house idiom
/// (see `content_ops::is_taken`) — so a collision is a clean 409, not an engine fault.
async fn menu_slug_taken(
    state: &AppState,
    slug: &str,
    exclude: Option<ObjectId>,
) -> Result<bool, AdminError> {
    let rows = state
        .store
        .filter(FilterSpec {
            type_name: TypeName::from(MENU_TYPE),
            field: "slug".to_owned(),
            op: Compare::Eq,
            value: Value::String(slug.to_owned()),
            limit: Some(4),
        })
        .await?;
    Ok(rows.into_iter().any(|o| Some(o.id) != exclude))
}

/// Read an item's `meta.new_tab` flag (false when absent).
fn item_new_tab(obj: &Object) -> bool {
    match obj.get("meta") {
        Some(Value::Json(j)) => j
            .get("new_tab")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false),
        _ => false,
    }
}

/// Serialize a [`LinkTarget`] into the `target` `String` column (tagged JSON). A
/// `Custom` URL is normalized to its sanitized/trimmed form FIRST, so the STORED
/// value is the clean one AND this is a second, independent scheme-guard even if a
/// caller reached here without [`validate_forest`].
fn target_to_value(target: &LinkTarget) -> Result<Value, AdminError> {
    let normalized = match target {
        LinkTarget::Custom { url } => LinkTarget::Custom {
            url: sanitize_href(url)?,
        },
        other => other.clone(),
    };
    serde_json::to_string(&normalized)
        .map(Value::String)
        .map_err(|e| internal(&format!("serializing menu target: {e}")))
}

/// Parse an item object's `target` column back into a [`LinkTarget`] (`None` on a
/// corrupt/absent value).
fn target_from_field(obj: &Object) -> Option<LinkTarget> {
    let raw = str_field(obj, "target")?;
    serde_json::from_str::<LinkTarget>(&raw).ok()
}

/// Resolve the slug for a new menu: an explicit slug (validated) or one derived from
/// the name. Errors if neither yields a usable single-segment slug.
fn resolve_slug(explicit: Option<&str>, name: &str) -> Result<String, AdminError> {
    match explicit.map(str::trim).filter(|s| !s.is_empty()) {
        Some(s) => super::content_ops::validate_slug(s),
        None => ferropress_core::slugify(name).ok_or_else(|| {
            AdminError::BadRequest(
                "could not derive a slug from the name; please provide a slug".to_owned(),
            )
        }),
    }
}

/// Validate a `Custom` link URL against the scheme allow-list, returning it trimmed
/// or a 400. The actual allow-list lives in [`ferropress_core::sanitize_href`] — THE
/// single source shared with the serve compose path (must-fix #6), so the write-time
/// verdict here and the render-time re-check there can never drift. This is the
/// write-time half of the two-layer XSS guard (render-time autoescape is the other).
pub(crate) fn sanitize_href(raw: &str) -> Result<String, AdminError> {
    ferropress_core::sanitize_href(raw).ok_or_else(|| {
        AdminError::BadRequest(format!(
            "the URL {:?} is not an allowed link target",
            raw.trim()
        ))
    })
}

/// Shorthand for a 500 from an internal invariant violation (never author-facing).
fn internal(msg: &str) -> AdminError {
    AdminError::Internal(CoreError::Store(msg.to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(client_id: &str, parent: Option<&str>) -> MenuItemNode {
        MenuItemNode {
            id: None,
            client_id: client_id.to_owned(),
            parent_client_id: parent.map(str::to_owned),
            label: client_id.to_owned(),
            target: LinkTarget::Custom {
                url: "/".to_owned(),
            },
            new_tab: false,
            resolved: None,
        }
    }

    #[test]
    fn sanitize_href_allows_safe_targets() {
        for ok in [
            "/about",
            "/",
            "#top",
            "?q=1",
            "about/team",
            "http://example.com",
            "https://example.com/x?y=1#z",
            "HTTPS://EXAMPLE.COM",
            "mailto:a@b.com",
            "tel:+15551234",
        ] {
            assert!(sanitize_href(ok).is_ok(), "expected {ok:?} to be allowed");
        }
    }

    #[test]
    fn sanitize_href_rejects_dangerous_targets() {
        for bad in [
            "javascript:alert(1)",
            "JavaScript:alert(1)",
            "java\tscript:alert(1)",
            "data:text/html,<script>",
            "vbscript:msgbox",
            "file:///etc/passwd",
            "blob:https://x",
            "//evil.example.com",
            "/\\evil.example.com",
            "\\\\evil",
            "  ",
            "",
        ] {
            assert!(
                sanitize_href(bad).is_err(),
                "expected {bad:?} to be rejected"
            );
        }
    }

    #[test]
    fn validate_forest_accepts_a_bounded_tree() {
        let items = vec![node("a", None), node("b", Some("a")), node("c", Some("b"))];
        assert!(validate_forest(&items).is_ok());
    }

    #[test]
    fn validate_forest_rejects_dupes_cycles_and_missing_parents() {
        // duplicate client_id
        assert!(validate_forest(&[node("a", None), node("a", None)]).is_err());
        // missing parent
        assert!(validate_forest(&[node("a", Some("ghost"))]).is_err());
        // self-parent (a cycle of length 1)
        assert!(validate_forest(&[node("a", Some("a"))]).is_err());
        // two-node cycle
        assert!(validate_forest(&[node("a", Some("b")), node("b", Some("a"))]).is_err());
    }

    #[test]
    fn validate_forest_enforces_depth() {
        // A chain deeper than MAX_MENU_DEPTH is rejected.
        let mut items = vec![node("n0", None)];
        for i in 1..=MAX_MENU_DEPTH + 1 {
            items.push(node(&format!("n{i}"), Some(&format!("n{}", i - 1))));
        }
        assert!(validate_forest(&items).is_err());
    }

    #[test]
    fn validate_forest_rejects_a_bad_custom_url() {
        let mut bad = node("a", None);
        bad.target = LinkTarget::Custom {
            url: "javascript:alert(1)".to_owned(),
        };
        assert!(validate_forest(&[bad]).is_err());
    }

    #[test]
    fn topo_order_places_parents_first() {
        // Deliberately out of order in the payload.
        let items = vec![node("c", Some("b")), node("a", None), node("b", Some("a"))];
        let Ok(ordered) = topo_order(&items) else {
            panic!("an acyclic forest must order");
        };
        let seq: Vec<&str> = ordered.iter().map(|n| n.client_id.as_str()).collect();
        assert!(seq.iter().position(|&x| x == "a") < seq.iter().position(|&x| x == "b"));
        assert!(seq.iter().position(|&x| x == "b") < seq.iter().position(|&x| x == "c"));
    }

    #[test]
    fn sibling_ordinals_are_contiguous_per_group() {
        let items = vec![
            node("a", None),
            node("b", None),
            node("a1", Some("a")),
            node("a2", Some("a")),
        ];
        let ord = sibling_ordinals(&items);
        assert_eq!(ord["a"], 0);
        assert_eq!(ord["b"], 1);
        assert_eq!(ord["a1"], 0);
        assert_eq!(ord["a2"], 1);
    }

    #[test]
    fn target_json_round_trips_through_the_column() {
        for t in [
            LinkTarget::Page { id: 7 },
            LinkTarget::Post { id: 9 },
            LinkTarget::Term { id: 3 },
            LinkTarget::Custom {
                url: "/free-reads".to_owned(),
            },
        ] {
            let Ok(Value::String(s)) = target_to_value(&t) else {
                panic!("target must serialize to a String");
            };
            let mut fields = FieldMap::new();
            fields.insert("target".to_owned(), Value::String(s));
            let obj = Object {
                type_name: TypeName::from(MENU_ITEM_TYPE),
                id: ObjectId(1),
                fields,
            };
            assert_eq!(target_from_field(&obj), Some(t));
        }
    }
}
