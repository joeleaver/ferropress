//! Theme menu locations: which menu each declared location shows.

use std::collections::{HashMap, HashSet};

use ferropress_core::query::{Compare, Edge, FilterSpec};
use ferropress_core::role::Capability;
use ferropress_core::value::{FieldMap, Object, ObjectId, TypeName, Value};
use ferropress_core::{MENU_LOCATION_TYPE, MENU_TYPE};

use super::super::model::{
    AssignLocationRequest, AssignLocationResponse, MenuLocationRow, MenuRef,
};
use super::super::store::touch_menu;
use crate::AppState;
use crate::admin::{AdminError, AuthedUser, reconcile_to_one};
use crate::fields::str_field;

/// Every location (`GET /admin/api/menus/locations`) the ACTIVE theme declares, joined with
/// its current menu binding (plus any stranded assignment so it can be cleared). Feeds the
/// admin's location-assignment UI.
pub async fn locations(
    state: &AppState,
    who: &AuthedUser,
) -> Result<Vec<MenuLocationRow>, AdminError> {
    who.require(Capability::ManageMenus)?;

    // The declared locations come from the live theme (matches what actually renders).
    let declared = state.theme.locations();
    // Current assignments: (location -> menu id), batched (no per-row link read).
    let assigned = load_location_assignments(state).await?;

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
    Ok(rows)
}

/// Bind `location` (`PUT /admin/api/menus/locations/{location}`) to a menu (`menu_id`), or
/// clear it (`menu_id` null/absent). One menu per location: `MenuLocation.location` is
/// `@unique`, so this upserts the single row (create-then-link on first bind, reconcile its
/// `menu` link on a rebind) under [`menu_lock`](crate::AppState::menu_lock).
pub async fn assign_location(
    state: &AppState,
    who: &AuthedUser,
    location: &str,
    body: &AssignLocationRequest,
) -> Result<AssignLocationResponse, AdminError> {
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
    let existing = find_location_row(state, &location).await?;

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
                    reconcile_to_one(&state.store, &menu_location_edge(row_id), Some(menu_oid))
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
            // (link/unlink are eventless on the store feed), so a REBIND (reconcile_to_one = link+unlink,
            // no object create/update/delete at all) would leave the serve regen loop's menu
            // reload untriggered and the public nav stale on the OLD menu; a FIRST bind's create
            // event also races the subsequent link. Bump the bound menu's `meta._rev` AFTER the
            // link so a reliable `Menu` Update event fires once the binding is committed, forcing
            // a settled reload. (A clear, below, deletes the row — which DOES emit — so it needs
            // no touch.)
            touch_menu(state, &menu).await?;
            Ok(AssignLocationResponse {
                location,
                menu: Some(MenuRef {
                    id: menu_id,
                    slug: str_field(&menu, "slug").unwrap_or_default(),
                    name: str_field(&menu, "name").unwrap_or_default(),
                }),
            })
        }
        None => {
            // Clear: drop the assignment row if one exists (idempotent otherwise).
            if let Some(row_id) = existing {
                state
                    .store
                    .delete(&TypeName::from(MENU_LOCATION_TYPE), row_id)
                    .await?;
            }
            Ok(AssignLocationResponse {
                location,
                menu: None,
            })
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
