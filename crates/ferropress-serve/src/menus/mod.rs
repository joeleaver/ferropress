//! Live nav menus for the public read path — structure held in memory, hrefs composed live.
//!
//! A [`Menu`](ferropress_core::Menu) is a named, nestable tree of
//! [`MenuItem`](ferropress_core::MenuItem)s; a [`MenuLocation`](ferropress_core::MenuLocation)
//! binds a theme *location* (`"primary"`, `"footer"`, …) to a menu (one location → at most
//! one menu; one menu may fill many locations). Menus are **chrome**: they frame every page
//! but bake into none, so — like [`SiteSettings`](crate::settings), the
//! [`AuthorDirectory`](crate::authors), and the [`RedirectMap`](crate::redirects) — they are
//! resolved LIVE, not cached into page envelopes. A menu edit therefore evicts **no** page.
//!
//! Two live handles cooperate (the design's resolution mechanism (b)):
//!   * this module's [`MenuHandle`] holds the menu **structure** — the item forest per
//!     location, each item carrying its label, typed [`LinkTarget`] (target *ids*, not hrefs),
//!     `new_tab`, and children. It is FULL-reloaded ([`load_menus`]) on a `Menu` / `MenuItem` /
//!     `MenuLocation` change only (menus are low-volume, so a rescan is cheap and immune to
//!     incremental-staleness — the [`RedirectMap`](crate::redirects) discipline).
//!   * the [`ContentIndex`](crate::content_index) resolves a `Post`/`Page` id → its live
//!     `(href, title)`, maintained incrementally off `Post`/`Page` changes.
//!
//! [`MenuSet::compose`] joins the two — pure, in-memory, ZERO store I/O — into the typed
//! [`MenuItemCtx`] tree the theme renders. Keeping it store-free is what lets the cache-hit
//! read path stay store-free: composing chrome must never re-open the store.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use ferropress_core::error::Result;
use ferropress_core::query::Edge;
use ferropress_core::store::RhypeStore;
use ferropress_core::value::{Object, ObjectId, TypeName, Value};
use ferropress_core::{
    LinkTarget, MENU_ITEM_TYPE, MENU_LOCATION_TYPE, MENU_TYPE, PAGE_TYPE, encode_path,
    sanitize_href,
};
use parking_lot::RwLock;
use serde::Serialize;

use crate::content_index::ContentIndex;
use crate::redirects::normalize_path;
use crate::taxonomies::TaxonomySet;

/// A defensive cap on how deep [`load_menus`] will descend when rebuilding a menu tree
/// from stored parent links. Guards against externally-corrupted data forming a loop; set
/// above [`MAX_NAV_DEPTH`] (nothing renders past the compose cap anyway) yet still bounded.
const MAX_LOAD_DEPTH: usize = 32;

/// The maximum nav nesting LEVELS [`MenuSet::compose`] will render (a top-level item is
/// level 1). A HARD cap, enforced at compose so the resolved tree can NEVER exceed it —
/// deeper descendants are dropped (only reachable via corrupt/legacy data, since the admin
/// write path caps saved depth at `MAX_NAV_DEPTH - 1` ancestors = this many levels).
///
/// It exists because the theme frames the nav through a RECURSIVE MiniJinja macro bounded by
/// the theme sandbox's `recursion_limit`; a tree deeper than that limit can render raises a
/// recursion error, and because the nav is live chrome on every page (no cache masks it) that
/// would 500 the whole public site. This cap sits comfortably below that limit (real nav menus
/// are 2-3 levels), so an admin-accepted menu always renders and corrupt data degrades to a
/// truncated menu, never a crash. The admin's `MAX_MENU_DEPTH` is defined in terms of this
/// constant, so the two bounds can never drift.
pub const MAX_NAV_DEPTH: usize = 6;

/// One node in a menu's structure tree: the item's label, its typed target (ids, not a
/// resolved href), whether it opens a new tab, and its ordered children. This is the
/// *stored* shape (what [`MenuHandle`] holds); [`MenuSet::compose`] turns it into the
/// resolved [`MenuItemCtx`] the theme renders.
#[derive(Debug, Clone, PartialEq)]
pub struct MenuNode {
    pub label: String,
    pub target: LinkTarget,
    pub new_tab: bool,
    pub children: Vec<MenuNode>,
}

/// The full set of live menus grouped by theme location: `location → its item forest`.
/// Cheap to clone (reloaded wholesale on a menu change), and read purely in memory.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MenuSet {
    by_location: BTreeMap<String, Vec<MenuNode>>,
}

impl MenuSet {
    /// Build a set directly from `location → forest` pairs — for tests + the loader.
    pub fn from_locations(entries: impl IntoIterator<Item = (String, Vec<MenuNode>)>) -> Self {
        Self {
            by_location: entries.into_iter().collect(),
        }
    }

    /// The item forest bound to `location`, if any (empty menus and unbound locations are absent).
    pub fn location(&self, location: &str) -> Option<&[MenuNode]> {
        self.by_location.get(location).map(Vec::as_slice)
    }

    /// Whether any location has a bound menu.
    pub fn is_empty(&self) -> bool {
        self.by_location.is_empty()
    }

    /// Compose every bound location's forest into the resolved [`MenuItemCtx`] trees the
    /// theme renders — the ONE join of menu structure with the live [`ContentIndex`]. Pure
    /// and store-free (the cache-hit read path depends on it staying so).
    ///
    /// Per item (see [`compose_node`]): a `Post`/`Page`/`Term`/`Custom` target resolves to an
    /// href (published-gated for content, live-archive for a term, scheme-allow-listed for a
    /// custom URL). An unresolvable LEAF is dropped; an unresolvable PARENT survives as a
    /// label-only entry keeping its subtree. `current_path` (the normalized request path, or
    /// `None` for a preview) marks the active item via EXACT normalized-path equality.
    /// `front_page_id` is the page shown at `/` (the setting): an item naming it links there.
    /// `parent_path` is the address of the page this one belongs under (the posts page, for a
    /// post or an archive; decoded, like `current_path`): the item linking there is marked
    /// [`current_parent`](MenuItemCtx::current_parent).
    ///
    /// A location whose forest composes to nothing is OMITTED from the map, so the theme's
    /// `{% if menus.<location> %}` cleanly falls back to its default chrome.
    pub fn compose(
        &self,
        index: &ContentIndex,
        taxonomies: &TaxonomySet,
        front_page_id: Option<u64>,
        current_path: Option<&str>,
        parent_path: Option<&str>,
    ) -> BTreeMap<String, Vec<MenuItemCtx>> {
        let links = Links {
            index,
            taxonomies,
            front_page_id,
            current_path,
            parent_path,
        };
        let mut out = BTreeMap::new();
        for (location, forest) in &self.by_location {
            let items: Vec<MenuItemCtx> = forest
                .iter()
                .filter_map(|node| compose_node(node, &links, 1))
                .collect();
            if !items.is_empty() {
                out.insert(location.clone(), items);
            }
        }
        out
    }
}

/// A fully-resolved menu item, ready for the theme. `href` is `None` for a label-only
/// entry (an unresolvable parent kept only to carry its subtree); the theme renders such
/// an entry as a `<span>`, never `href="#"` or `href=""`. Fields are minimal + typed —
/// NEVER the raw item `meta` — and `label`/`href` are plain strings the template emits
/// WITHOUT `|safe` (autoescape + the [`sanitize_href`] allow-list are the two XSS layers).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct MenuItemCtx {
    pub label: String,
    pub href: Option<String>,
    /// When true, the theme hardcodes `target="_blank" rel="noopener noreferrer"` — the
    /// item never supplies its own `rel`/`target`.
    pub new_tab: bool,
    /// `true` iff this item's href is the current page (EXACT normalized-path equality).
    pub aria_current: bool,
    /// `true` iff this item links to the page the current one belongs under (the posts page,
    /// while a post, an archive, search results or a 404 is shown) and is not itself current:
    /// an item never carries both flags.
    pub current_parent: bool,
    pub children: Vec<MenuItemCtx>,
}

/// What the items of one composition resolve against.
struct Links<'a> {
    index: &'a ContentIndex,
    taxonomies: &'a TaxonomySet,
    /// The page shown at `/`, if the site has a static front page.
    front_page_id: Option<u64>,
    /// The page the menu is shown on, if an item can be current there.
    current_path: Option<&'a str>,
    /// The page that one belongs under, if any.
    parent_path: Option<&'a str>,
}

/// A target resolved to its live href + (for content) its live title.
struct ResolvedTarget {
    /// For a Post, Page or Term, the site path in the decoded form paths are stored and
    /// compared in (`ferropress_core::url`'s `request_path` module): the theme receives it
    /// percent-encoded, and the current-item check compares it as it is. For a `Custom` URL,
    /// the URL as typed (after the scheme allow-list): sent and compared as written.
    href: String,
    /// Whether `href` is a site path this resolution built (Post, Page, Term), not a
    /// `Custom` URL.
    local: bool,
    /// The target's current title — used as the label when the item's own label is blank.
    /// `None` for a `Custom` URL (whose blank-label fallback is the URL itself).
    live_title: Option<String>,
}

/// Resolve one [`LinkTarget`] to its live href, or `None` when it currently resolves to
/// nothing (an unpublished/absent Post/Page, a `Term` deleted since the item was saved, or a
/// `Custom` URL that fails the scheme allow-list — the defensive render-time half of the
/// two-layer XSS guard).
fn resolve_target(target: &LinkTarget, links: &Links<'_>) -> Option<ResolvedTarget> {
    let Links {
        index, taxonomies, ..
    } = links;
    match target {
        LinkTarget::Post { id } => index.post(*id).map(|e| ResolvedTarget {
            href: e.href.clone(),
            local: true,
            live_title: Some(e.title.clone()),
        }),
        LinkTarget::Page { id } => {
            let title = index.page(*id)?.title.clone();
            Some(ResolvedTarget {
                href: index.canonical_href(PAGE_TYPE, *id, links.front_page_id)?,
                local: true,
                live_title: Some(title),
            })
        }
        // The term's own canonical archive href (the full ancestor chain) + its live name —
        // same id/name split as Post/Page, resolved from the live TaxonomySet rather than the
        // ContentIndex. A deleted term (or corrupt data) resolves to `None` exactly like a
        // deleted Post/Page: a leaf drops, a parent-with-children survives as a label-only span.
        LinkTarget::Term { id } => {
            let name = taxonomies.term(*id)?.name.clone();
            let href = taxonomies.archive_href(*id)?;
            Some(ResolvedTarget {
                href,
                local: true,
                live_title: Some(name),
            })
        }
        LinkTarget::Custom { url } => sanitize_href(url).map(|href| ResolvedTarget {
            href,
            local: false,
            live_title: None,
        }),
    }
}

/// Compose one stored [`MenuNode`] (and its subtree) into a [`MenuItemCtx`], or `None` when
/// it should be dropped. Children are composed first, so the parent's keep/drop decision can
/// see whether any survived:
///   * target resolves → a normal link; a blank label falls back to the target's live title
///     (content) or its URL (custom);
///   * target does not resolve, but a child survived → a label-only entry keeping the subtree;
///   * target does not resolve and no child survived → dropped (never an empty/`#` link).
fn compose_node(node: &MenuNode, links: &Links<'_>, depth: usize) -> Option<MenuItemCtx> {
    // Hard render-depth cap: never emit a tree deeper than the theme's recursive nav macro can
    // render (see [`MAX_NAV_DEPTH`]). At the cap, descendants are dropped rather than risk a
    // site-wide 500. Only reachable via corrupt/legacy data — the admin write path caps saved
    // depth to this bound — so a truncation warns loudly.
    let children: Vec<MenuItemCtx> = if depth >= MAX_NAV_DEPTH {
        if !node.children.is_empty() {
            tracing::warn!(
                depth,
                "nav menu nested past the render cap; truncating deeper items",
            );
        }
        Vec::new()
    } else {
        node.children
            .iter()
            .filter_map(|child| compose_node(child, links, depth + 1))
            .collect()
    };

    match resolve_target(&node.target, links) {
        Some(resolved) => {
            let label = if node.label.trim().is_empty() {
                resolved
                    .live_title
                    .filter(|t| !t.trim().is_empty())
                    .unwrap_or_else(|| resolved.href.clone())
            } else {
                node.label.clone()
            };
            let aria_current = links
                .current_path
                .map(|cp| {
                    href_is_current(&resolved.href, resolved.local, cp)
                        || (cp == "/"
                            && !resolved.local
                            && is_front_pages_own(&resolved.href, links))
                })
                .unwrap_or(false);
            let current_parent = !aria_current
                && links
                    .parent_path
                    .is_some_and(|pp| href_is_current(&resolved.href, resolved.local, pp));
            // A site path is sent percent-encoded once; a custom URL exactly as written.
            let href = if resolved.local {
                encode_path(&resolved.href)
            } else {
                resolved.href
            };
            Some(MenuItemCtx {
                label,
                href: Some(href),
                new_tab: node.new_tab,
                aria_current,
                current_parent,
                children,
            })
        }
        None => {
            if children.is_empty() {
                None
            } else {
                // Unresolvable parent: keep it as a label-only span so its resolvable
                // descendants aren't orphaned. A new tab is meaningless without an href.
                Some(MenuItemCtx {
                    label: node.label.clone(),
                    href: None,
                    new_tab: false,
                    aria_current: false,
                    current_parent: false,
                    children,
                })
            }
        }
    }
}

/// Compose one menu's item forest on its own, outside any location — the Navigation Menu
/// widget's renderer. Same resolution and drop rules as [`MenuSet::compose`]; no item is
/// "current", because the widget's HTML is rendered once for every page.
pub(crate) fn compose_forest(
    forest: &[MenuNode],
    index: &ContentIndex,
    taxonomies: &TaxonomySet,
    front_page_id: Option<u64>,
) -> Vec<MenuItemCtx> {
    let links = Links {
        index,
        taxonomies,
        front_page_id,
        current_path: None,
        parent_path: None,
    };
    forest
        .iter()
        .filter_map(|node| compose_node(node, &links, 1))
        .collect()
}

/// Whether `href` addresses the page at `current_path`: EXACT equality of the two normalized paths
/// (never a prefix, so `/` isn't "current" on every page). `current_path` is decoded (the
/// request path as the page fallback decoded it, or a listing's own decoded href). A `local`
/// href is a decoded site path, compared as it is; a custom URL is written as a link would be
/// (`/caf%C3%A9`, or `/café`), so its path is decoded first exactly as a request for it would
/// be, after its `?query`/`#fragment` is stripped. An external URL never equals the
/// site-relative request path.
fn href_is_current(href: &str, local: bool, current_path: &str) -> bool {
    if local {
        return normalize_path(href) == normalize_path(current_path);
    }
    let path_only = href.split(['#', '?']).next().unwrap_or(href);
    ferropress_core::decode_request_path(path_only)
        .is_some_and(|decoded| normalize_path(&decoded) == normalize_path(current_path))
}

/// Whether a custom URL is the static front page's own address. It stays as typed, and a
/// visitor who follows it is redirected to `/`: the item is the current one there.
fn is_front_pages_own(url: &str, links: &Links<'_>) -> bool {
    links
        .index
        .front_page_href(links.front_page_id)
        .is_some_and(|own| href_is_current(url, false, own))
}

/// Read the whole menu set from the store: scan [`MenuLocation`](ferropress_core::MenuLocation)
/// for each `location → menu` binding, then rebuild each referenced menu's item forest. Used
/// for the boot seed AND the per-change reload — menus are low-volume, so a full rebuild on a
/// `Menu`/`MenuItem`/`MenuLocation` change is cheap and robust (the redirect-table discipline).
///
/// `MenuLocation.location` is `@unique`, so a location maps to one menu; a duplicate (only
/// possible from externally-corrupted data) resolves deterministically to the lowest menu id.
pub async fn load_menus(store: &Arc<dyn RhypeStore>) -> Result<MenuSet> {
    // Collect (location, menu_id) bindings.
    let mut assignments: Vec<(String, ObjectId)> = Vec::new();
    for row in store.scan(&TypeName::from(MENU_LOCATION_TYPE)).await? {
        let location = match row.get("location") {
            Some(Value::String(s)) if !s.is_empty() => s.clone(),
            _ => continue,
        };
        let Some(menu_id) = single_link(store, MENU_LOCATION_TYPE, row.id, "menu").await? else {
            continue; // a location bound to no menu contributes nothing
        };
        assignments.push((location, menu_id));
    }
    // Deterministic dedupe: lowest menu id wins a (should-be-impossible) duplicate location.
    assignments.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.0.cmp(&b.1.0)));

    let mut forests: HashMap<u64, Vec<MenuNode>> = HashMap::new();
    let mut by_location: BTreeMap<String, Vec<MenuNode>> = BTreeMap::new();
    for (location, menu_id) in assignments {
        if by_location.contains_key(&location) {
            continue; // keep the first (lowest-menu-id) binding
        }
        let forest = match forests.get(&menu_id.0) {
            Some(forest) => forest.clone(),
            None => {
                let forest = load_menu_forest(store, menu_id).await?;
                forests.insert(menu_id.0, forest.clone());
                forest
            }
        };
        by_location.insert(location, forest);
    }
    Ok(MenuSet { by_location })
}

/// One flat menu item read from the store, before the tree is assembled.
struct ItemRow {
    id: u64,
    parent: Option<u64>,
    order: i32,
    label: String,
    target: LinkTarget,
    new_tab: bool,
}

/// Rebuild a single menu's item forest from the store: fetch its items (one batched
/// `get_many` + one batched parent `get_links_many`, no N+1), parse each target (a row
/// with an unparseable target is skipped + logged, never aborting the load), and assemble
/// the tree ordered by `(item_order, id)` per sibling group.
pub(crate) async fn load_menu_forest(
    store: &Arc<dyn RhypeStore>,
    menu_id: ObjectId,
) -> Result<Vec<MenuNode>> {
    let items_edge = Edge {
        type_name: TypeName::from(MENU_TYPE),
        id: menu_id,
        field: "items".to_owned(),
    };
    let item_ids: Vec<ObjectId> = store
        .get_links(&items_edge)
        .await?
        .into_iter()
        .map(|(id, _)| id)
        .collect();
    if item_ids.is_empty() {
        return Ok(Vec::new());
    }

    let objs = store
        .get_many(&TypeName::from(MENU_ITEM_TYPE), &item_ids)
        .await?;
    let by_id: HashMap<u64, Object> = objs.into_iter().map(|o| (o.id.0, o)).collect();
    let parents = store
        .get_links_many(&TypeName::from(MENU_ITEM_TYPE), &item_ids, "parent")
        .await?;

    let mut rows: Vec<ItemRow> = Vec::with_capacity(item_ids.len());
    for (iid, parent_ids) in item_ids.iter().zip(parents) {
        let Some(obj) = by_id.get(&iid.0) else {
            continue; // a live inverse edge should always resolve; a gap is transient
        };
        let Some(target) = parse_target(obj) else {
            // Our writes are always valid tagged JSON, so an unparseable target is external
            // / forward-compat corruption. Skip + log (the render path can't surface it);
            // the admin loader FAILS loud on the same row so it is never silently re-saved.
            tracing::warn!(
                item = iid.0,
                "skipping a menu item with an unparseable target",
            );
            continue;
        };
        rows.push(ItemRow {
            id: iid.0,
            parent: parent_ids.into_iter().next().map(|p| p.0),
            order: i32_field(obj, "item_order"),
            label: str_field(obj, "label"),
            target,
            new_tab: new_tab_of(obj),
        });
    }

    Ok(assemble_tree(rows))
}

/// Assemble flat [`ItemRow`]s into a nested [`MenuNode`] forest, ordered by `(order, id)`
/// within each sibling group. A row whose `parent` is not itself a row in this menu is
/// promoted to a root (never dropped); a visited-set + depth cap make a corrupt parent
/// cycle terminate safely (unreachable cyclic nodes are dropped rather than looping).
fn assemble_tree(rows: Vec<ItemRow>) -> Vec<MenuNode> {
    let valid: HashSet<u64> = rows.iter().map(|r| r.id).collect();
    let mut children_of: HashMap<Option<u64>, Vec<ItemRow>> = HashMap::new();
    for row in rows {
        let key = match row.parent {
            Some(p) if valid.contains(&p) => Some(p),
            _ => None, // orphan / top-level → a root
        };
        children_of.entry(key).or_default().push(row);
    }
    for group in children_of.values_mut() {
        group.sort_by(|a, b| a.order.cmp(&b.order).then(a.id.cmp(&b.id)));
    }
    let mut visited: HashSet<u64> = HashSet::new();
    build_children(None, &children_of, &mut visited, 0)
}

fn build_children(
    parent: Option<u64>,
    children_of: &HashMap<Option<u64>, Vec<ItemRow>>,
    visited: &mut HashSet<u64>,
    depth: usize,
) -> Vec<MenuNode> {
    if depth > MAX_LOAD_DEPTH {
        return Vec::new();
    }
    let Some(group) = children_of.get(&parent) else {
        return Vec::new();
    };
    let mut out = Vec::with_capacity(group.len());
    for row in group {
        if !visited.insert(row.id) {
            continue; // already placed → a cycle; skip to terminate
        }
        let children = build_children(Some(row.id), children_of, visited, depth + 1);
        out.push(MenuNode {
            label: row.label.clone(),
            target: row.target.clone(),
            new_tab: row.new_tab,
            children,
        });
    }
    out
}

/// Parse a menu item's `target` column back into a [`LinkTarget`] (`None` on a corrupt value).
fn parse_target(obj: &Object) -> Option<LinkTarget> {
    match obj.get("target") {
        Some(Value::String(raw)) => serde_json::from_str::<LinkTarget>(raw).ok(),
        _ => None,
    }
}

/// A menu item's `meta.new_tab` flag (false when absent).
fn new_tab_of(obj: &Object) -> bool {
    match obj.get("meta") {
        Some(Value::Json(j)) => j
            .get("new_tab")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false),
        _ => false,
    }
}

/// A `String` field read (empty when absent / not a string).
fn str_field(obj: &Object, field: &str) -> String {
    match obj.get(field) {
        Some(Value::String(s)) => s.clone(),
        _ => String::new(),
    }
}

/// An `i32` field read (0 when absent / wrong type).
fn i32_field(obj: &Object, field: &str) -> i32 {
    match obj.get(field) {
        Some(Value::I32(n)) => *n,
        _ => 0,
    }
}

/// The single target of a to-one relation `field` on `(type_name, id)`, if linked.
async fn single_link(
    store: &Arc<dyn RhypeStore>,
    type_name: &str,
    id: ObjectId,
    field: &str,
) -> Result<Option<ObjectId>> {
    let edge = Edge {
        type_name: TypeName::from(type_name),
        id,
        field: field.to_owned(),
    };
    Ok(store
        .get_links(&edge)
        .await?
        .into_iter()
        .next()
        .map(|(target, _)| target))
}

/// A cheaply-cloneable handle to the current live [`MenuSet`], shared between the read path
/// (which frames every page's nav) and the regen loop (which reloads it on a menu change).
/// Same read/write discipline as [`RedirectHandle`](crate::redirects::RedirectHandle): reads
/// clone the inner `Arc` under a short read lock; a reload swaps the `Arc` under a short write
/// lock, so a render never sees a half-updated set.
#[derive(Clone)]
pub struct MenuHandle(Arc<RwLock<Arc<MenuSet>>>);

impl MenuHandle {
    /// Seed the handle with an initial set (built at startup from the store).
    pub fn new(initial: MenuSet) -> Self {
        Self(Arc::new(RwLock::new(Arc::new(initial))))
    }

    /// The current set snapshot (cheap `Arc` clone). Hold it for one render.
    pub fn current(&self) -> Arc<MenuSet> {
        Arc::clone(&self.0.read())
    }

    /// Replace the current set (a full reload).
    pub fn set(&self, next: MenuSet) {
        *self.0.write() = Arc::new(next);
    }
}

impl Default for MenuHandle {
    /// An empty set — the state before the store is read (and what tests get without wiring
    /// menus; every location falls back to its theme default).
    fn default() -> Self {
        Self::new(MenuSet::default())
    }
}

#[cfg(test)]
mod tests;
