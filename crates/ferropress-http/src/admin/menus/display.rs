//! Loading a menu for the editor: its identity, its item forest in display order, and
//! each item's resolved title/href sidecar.

use std::collections::HashMap;

use ferropress_core::LinkTarget;
use ferropress_core::value::{Object, ObjectId, TypeName};
use ferropress_core::{MENU_ITEM_TYPE, MENU_TYPE, PAGE_TYPE, POST_TYPE};

use super::model::{MenuDetail, MenuItemNode, ResolvedTarget};
use super::store::{
    internal, is_published, item_new_tab, menu_auto_add, menu_item_ids, menu_rev, target_from_field,
};
use crate::AppState;
use crate::admin::AdminError;
use crate::fields::{i32_field, str_field};

/// Build the full [`MenuDetail`] for menu `id`: its identity + item forest (flat, in
/// `(item_order, id)` order) + each item's resolved-display sidecar. Shared by
/// [`super::service::get_one`] AND [`super::service::save_items`] so a load and a save-response are byte-identical —
/// the save is thus AUTHORITATIVE (the client re-seeds its editor from the PUT's 200,
/// learning every new item's real id in the same response, with no fallible second
/// GET that could otherwise leave `id: None` rows the next save would duplicate).
pub(super) async fn load_menu_detail(state: &AppState, id: u64) -> Result<MenuDetail, AdminError> {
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
        rev: menu_rev(&menu),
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

/// Where a menu links the published `type_name` object `id`: `/` for the static front page,
/// else its `own` address. The same rule compose follows
/// ([`canonical_href`](ferropress_serve::ContentIndex::canonical_href)).
pub(super) fn shown_at(state: &AppState, type_name: &str, id: u64, own: String) -> String {
    if type_name == PAGE_TYPE && state.settings.current().front_page_id == Some(id) {
        "/".to_owned()
    } else {
        own
    }
}

/// Batch-fetch `type_name` objects by id, mapping each to its [`ResolvedTarget`]
/// display: `title` always, `href` only when the object is currently PUBLISHED —
/// derived via [`ferropress_serve::content_index::href_from_fields`], the SAME
/// function the compose path uses, so an admin-shown href can never drift from the
/// rendered one (empty-key → `None` included, and `/` for the static front page:
/// [`shown_at`]). A missing id simply has no entry (the caller shows a "deleted"
/// placeholder).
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
                .map(|own| shown_at(state, type_name, obj.id.0, own))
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
