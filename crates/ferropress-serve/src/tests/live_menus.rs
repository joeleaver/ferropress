//! Nav menus through the live regen loop. Menus are live chrome: a menu edit must show on
//! pages that are already cached (no page is regenerated for it), and a menu item that
//! targets a post must follow that post when its slug changes.

use ferropress_core::{LinkTarget, MENU_ITEM_TYPE, MENU_TYPE};

use super::live_site::LiveSite;
use super::*;
use crate::Resolved;
use crate::menus::load_tests::{ItemSeed, bind_location, seed_item, seed_menu};

/// The nav link the default theme renders for a menu item (`/` escaped as `&#x2f;`).
fn nav_link(href: &str, label: &str) -> String {
    format!(r#"<a href="{}">{label}</a>"#, href.replace('/', "&#x2f;"))
}

/// Bump the menu's `meta._rev`, the settling write the admin makes after an item's links.
async fn touch_menu(site: &LiveSite, menu: ObjectId, rev: i64) {
    site.update(
        MENU_TYPE,
        menu,
        vec![("meta", Value::Json(serde_json::json!({ "_rev": rev })))],
    )
    .await;
}

/// Adding items to a menu (the admin creates each item, links it, then settles the menu)
/// shows them in the nav of a page cached before the edit, with the new-tab flag honored,
/// and deleting an item takes it out again. The cached page itself is never rewritten.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_menu_edit_shows_on_an_already_cached_page() {
    let mut site = LiveSite::new();
    let post = seed_post(&site.store, SLUG, Status::Published).await;
    let menu = seed_menu(&site.store, "main").await;
    bind_location(&site.store, "primary", menu).await;
    site.start().await;

    let before = site.html("/").await;
    assert!(!before.contains(&nav_link("/hello-world", "Blog")));
    let cached_front = site.blobs.get(&cache_key("/")).await.unwrap();

    seed_item(
        &site.store,
        menu,
        ItemSeed::new("Blog", 0, LinkTarget::Post { id: post.0 }),
    )
    .await;
    let mut external = ItemSeed::new(
        "Shop",
        1,
        LinkTarget::Custom {
            url: "https://shop.example.com/".to_owned(),
        },
    );
    external.new_tab = true;
    let shop = seed_item(&site.store, menu, external).await;
    touch_menu(&site, menu, 1).await;

    let html = site
        // Each item's create reloads the menus too, so wait for the settled state with both.
        .html_once("/", "the nav lists both new items", |html| {
            html.contains(&nav_link("/hello-world", "Blog")) && html.contains(">Shop</a>")
        })
        .await;
    assert!(
        html.contains(
            r#"<a href="https:&#x2f;&#x2f;shop.example.com&#x2f;" target="_blank" rel="noopener noreferrer">Shop</a>"#
        ),
        "a new-tab item opens in a new tab:\n{html}"
    );
    let blog = html.find(&nav_link("/hello-world", "Blog")).unwrap();
    assert!(
        blog < html.find(">Shop</a>").unwrap(),
        "items keep their order"
    );
    assert_eq!(
        site.blobs.get(&cache_key("/")).await.unwrap(),
        cached_front,
        "a menu edit regenerates no page"
    );

    site.store
        .delete(&TypeName::from(MENU_ITEM_TYPE), shop)
        .await
        .expect("delete the shop item");
    site.html_once("/", "the deleted item leaves the nav", |html| {
        !html.contains(">Shop</a>")
    })
    .await;
}

/// Renaming a post that a menu targets moves the nav link to the new URL with no menu edit,
/// and the old URL stops serving: its cached page is evicted, not left behind.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_renamed_post_moves_its_nav_link_and_drops_its_old_page() {
    let mut site = LiveSite::new();
    let post = seed_post(&site.store, SLUG, Status::Published).await;
    let menu = seed_menu(&site.store, "main").await;
    bind_location(&site.store, "primary", menu).await;
    seed_item(
        &site.store,
        menu,
        ItemSeed::new("Blog", 0, LinkTarget::Post { id: post.0 }),
    )
    .await;
    site.start().await;

    let old = site.html("/hello-world").await;
    assert!(
        old.contains(r#"<a href="&#x2f;hello-world" aria-current="page">Blog</a>"#),
        "the nav marks the post's own page current:\n{old}"
    );
    assert!(site.blobs.exists(&cache_key("/hello-world")).await.unwrap());

    site.update(
        POST_TYPE,
        post,
        vec![("slug", Value::String("hello-again".to_owned()))],
    )
    .await;

    site.html_once("/", "the nav link follows the rename", |html| {
        html.contains(&nav_link("/hello-again", "Blog"))
            && !html.contains(&nav_link("/hello-world", "Blog"))
    })
    .await;
    site.html("/hello-again").await;
    assert!(
        site.blobs.get(&cache_key("/hello-world")).await.is_err(),
        "the old permalink's cache cell is evicted"
    );
    assert!(
        matches!(site.serve("/hello-world").await, Resolved::NotFound),
        "the old URL no longer serves the post"
    );
}
