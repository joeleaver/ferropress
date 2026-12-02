//! [`load_menus`] against a real embedded store: the item forest is rebuilt from stored
//! rows and links (nesting, sibling order, `new_tab`, location bindings), and corrupt data
//! (an unparseable target, a parent cycle, a chain deeper than any nav) degrades instead of
//! failing or looping.

use std::collections::HashMap;
use std::path::Path;

use ferropress_store_embedded::EmbeddedStore;
use serde_json::json;

use super::*;

pub(crate) fn open_store(dir: &Path) -> Arc<dyn RhypeStore> {
    Arc::new(EmbeddedStore::open(dir.join("db")).expect("open embedded store"))
}

fn link_edge(type_name: &str, id: ObjectId, field: &str) -> Edge {
    Edge {
        type_name: TypeName::from(type_name),
        id,
        field: field.to_owned(),
    }
}

/// Create a `Menu` row; returns its id.
pub(crate) async fn seed_menu(store: &Arc<dyn RhypeStore>, slug: &str) -> ObjectId {
    let fields = HashMap::from([
        ("slug".to_owned(), Value::String(slug.to_owned())),
        ("name".to_owned(), Value::String(slug.to_owned())),
        ("meta".to_owned(), Value::Json(json!({}))),
    ]);
    store
        .create(&TypeName::from(MENU_TYPE), fields)
        .await
        .expect("seed a menu")
}

/// Bind theme `location` to `menu`, as the admin's location picker does.
pub(crate) async fn bind_location(store: &Arc<dyn RhypeStore>, location: &str, menu: ObjectId) {
    let fields = HashMap::from([("location".to_owned(), Value::String(location.to_owned()))]);
    let row = store
        .create(&TypeName::from(MENU_LOCATION_TYPE), fields)
        .await
        .expect("seed a menu location");
    store
        .link(
            &link_edge(MENU_LOCATION_TYPE, row, "menu"),
            menu,
            HashMap::new(),
        )
        .await
        .expect("bind the location");
}

/// One stored menu item: its row fields, then its `menu` and optional `parent` links.
/// `target` is the raw stored column, so a test can store a corrupt one.
pub(crate) struct ItemSeed<'a> {
    pub(crate) label: &'a str,
    pub(crate) order: i32,
    pub(crate) target: String,
    pub(crate) new_tab: bool,
    pub(crate) parent: Option<ObjectId>,
}

impl ItemSeed<'_> {
    pub(crate) fn new(label: &str, order: i32, target: LinkTarget) -> ItemSeed<'_> {
        ItemSeed {
            label,
            order,
            target: serde_json::to_string(&target).expect("a target serializes"),
            new_tab: false,
            parent: None,
        }
    }

    pub(crate) fn under(mut self, parent: ObjectId) -> Self {
        self.parent = Some(parent);
        self
    }
}

/// Store `item` in `menu`; returns its id.
pub(crate) async fn seed_item(
    store: &Arc<dyn RhypeStore>,
    menu: ObjectId,
    item: ItemSeed<'_>,
) -> ObjectId {
    let fields = HashMap::from([
        ("label".to_owned(), Value::String(item.label.to_owned())),
        ("item_order".to_owned(), Value::I32(item.order)),
        ("target".to_owned(), Value::String(item.target)),
        (
            "meta".to_owned(),
            Value::Json(json!({ "new_tab": item.new_tab })),
        ),
    ]);
    let id = store
        .create(&TypeName::from(MENU_ITEM_TYPE), fields)
        .await
        .expect("seed a menu item");
    store
        .link(&link_edge(MENU_ITEM_TYPE, id, "menu"), menu, HashMap::new())
        .await
        .expect("link the item to its menu");
    if let Some(parent) = item.parent {
        set_parent(store, id, parent).await;
    }
    id
}

async fn set_parent(store: &Arc<dyn RhypeStore>, item: ObjectId, parent: ObjectId) {
    store
        .link(
            &link_edge(MENU_ITEM_TYPE, item, "parent"),
            parent,
            HashMap::new(),
        )
        .await
        .expect("link the item to its parent");
}

fn custom(url: &str) -> LinkTarget {
    LinkTarget::Custom {
        url: url.to_owned(),
    }
}

fn node(label: &str, target: LinkTarget, new_tab: bool, children: Vec<MenuNode>) -> MenuNode {
    MenuNode {
        label: label.to_owned(),
        target,
        new_tab,
        children,
    }
}

/// How many levels deep `forest` goes (0 for an empty forest).
fn depth(forest: &[MenuNode]) -> usize {
    forest
        .iter()
        .map(|n| 1 + depth(&n.children))
        .max()
        .unwrap_or(0)
}

/// The admin's shape of a menu: roots and children each ordered by `item_order` then id,
/// `new_tab` read from `meta`, one menu filling two locations. An item whose stored target
/// does not parse is skipped, an item whose parent belongs to another menu is promoted to a
/// root, and a location bound to no menu contributes nothing.
#[tokio::test]
async fn load_menus_rebuilds_the_stored_forest() {
    let tmp = tempfile::tempdir().unwrap();
    let store = open_store(tmp.path());
    let main = seed_menu(&store, "main").await;
    let other = seed_menu(&store, "other").await;
    let foreign_parent =
        seed_item(&store, other, ItemSeed::new("Elsewhere", 0, custom("/x"))).await;

    // Created out of display order, so a forest in creation order fails.
    let blog = ItemSeed::new("Blog", 1, LinkTarget::Post { id: 7 });
    seed_item(&store, main, blog).await;
    let about = seed_item(
        &store,
        main,
        ItemSeed::new("About", 1, LinkTarget::Page { id: 3 }),
    )
    .await;
    seed_item(&store, main, ItemSeed::new("Home", 0, custom("/"))).await;
    let mut team = ItemSeed::new("Team", 1, custom("https://example.com/team")).under(about);
    team.new_tab = true;
    seed_item(&store, main, team).await;
    seed_item(
        &store,
        main,
        ItemSeed::new("History", 0, custom("/history")).under(about),
    )
    .await;
    let mut corrupt = ItemSeed::new("Corrupt", 0, custom("/never"));
    corrupt.target = "{not json".to_owned();
    seed_item(&store, main, corrupt).await;
    seed_item(
        &store,
        main,
        ItemSeed::new("Stray", 9, custom("/stray")).under(foreign_parent),
    )
    .await;

    bind_location(&store, "primary", main).await;
    bind_location(&store, "footer", main).await;
    let unbound = HashMap::from([("location".to_owned(), Value::String("sidebar".to_owned()))]);
    store
        .create(&TypeName::from(MENU_LOCATION_TYPE), unbound)
        .await
        .expect("an unbound location");

    let set = load_menus(&store).await.expect("load_menus");

    let expected = vec![
        node("Home", custom("/"), false, vec![]),
        node("Blog", LinkTarget::Post { id: 7 }, false, vec![]),
        node(
            "About",
            LinkTarget::Page { id: 3 },
            false,
            vec![
                node("History", custom("/history"), false, vec![]),
                node("Team", custom("https://example.com/team"), true, vec![]),
            ],
        ),
        node("Stray", custom("/stray"), false, vec![]),
    ];
    assert_eq!(set.location("primary"), Some(expected.as_slice()));
    assert_eq!(
        set.location("footer"),
        Some(expected.as_slice()),
        "one menu fills both locations"
    );
    assert_eq!(
        set.location("sidebar"),
        None,
        "an unbound location is absent"
    );
}

/// A parent cycle (only reachable through corrupt data) neither loops nor takes the rest of
/// the menu down: the cyclic items are dropped, the others load.
#[tokio::test]
async fn a_parent_cycle_is_dropped_and_the_rest_loads() {
    let tmp = tempfile::tempdir().unwrap();
    let store = open_store(tmp.path());
    let main = seed_menu(&store, "main").await;
    seed_item(&store, main, ItemSeed::new("Kept", 0, custom("/kept"))).await;
    let x = seed_item(&store, main, ItemSeed::new("X", 1, custom("/x"))).await;
    let y = seed_item(&store, main, ItemSeed::new("Y", 2, custom("/y")).under(x)).await;
    set_parent(&store, x, y).await;
    let own = seed_item(&store, main, ItemSeed::new("Self", 3, custom("/self"))).await;
    set_parent(&store, own, own).await;
    bind_location(&store, "primary", main).await;

    let set = load_menus(&store).await.expect("load_menus");
    assert_eq!(
        set.location("primary"),
        Some([node("Kept", custom("/kept"), false, vec![])].as_slice())
    );
}

/// A parent chain deeper than any nav loads bounded (the load cap), and composing it renders
/// no deeper than [`MAX_NAV_DEPTH`].
#[tokio::test]
async fn a_chain_deeper_than_the_caps_loads_and_renders_bounded() {
    let tmp = tempfile::tempdir().unwrap();
    let store = open_store(tmp.path());
    let main = seed_menu(&store, "main").await;
    let mut parent = None;
    for level in 0..MAX_LOAD_DEPTH + 8 {
        let label = format!("L{level}");
        let mut seed = ItemSeed::new(&label, 0, custom(&format!("/l{level}")));
        seed.parent = parent;
        parent = Some(seed_item(&store, main, seed).await);
    }
    bind_location(&store, "primary", main).await;

    let set = load_menus(&store).await.expect("load_menus");
    let forest = set.location("primary").expect("the chain loads");
    assert_eq!(forest[0].label, "L0", "the chain hangs off its real root");
    assert_eq!(depth(forest), MAX_LOAD_DEPTH + 1);

    let composed = set.compose(&ContentIndex::default(), &TaxonomySet::default(), Some("/"));
    let mut levels = 0;
    let mut items = composed.get("primary").map(Vec::as_slice).unwrap_or(&[]);
    while let Some(first) = items.first() {
        levels += 1;
        items = &first.children;
    }
    assert_eq!(levels, MAX_NAV_DEPTH);
}

/// A menu with no items, or a store with no locations, loads as an empty set.
#[tokio::test]
async fn an_empty_menu_loads_as_an_empty_forest() {
    let tmp = tempfile::tempdir().unwrap();
    let store = open_store(tmp.path());
    assert!(load_menus(&store).await.expect("load_menus").is_empty());

    let main = seed_menu(&store, "main").await;
    bind_location(&store, "primary", main).await;
    let set = load_menus(&store).await.expect("load_menus");
    assert_eq!(set.location("primary"), Some([].as_slice()));
}
