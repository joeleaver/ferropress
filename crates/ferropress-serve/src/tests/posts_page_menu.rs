//! `current_parent`: the posts page's menu item on every page of the site's posts (a post, an
//! archive, search, a 404), as WordPress's `current_page_parent`. It follows the setting and
//! the menu on cached pages, which are not rebuilt for it.

use super::live_site::{LiveSite, wait_until};
use super::page_kinds::{every_page, probe_theme, seed};
use super::widgets::link;
use super::*;
use ferropress_core::{MENU_ITEM_TYPE, MENU_LOCATION_TYPE, MENU_TYPE};

/// Seed a page at `/{slug}`.
async fn seed_page_at(store: &Arc<dyn RhypeStore>, slug: &str) -> ObjectId {
    let id = seed_page(store, slug, Status::Published, slug).await;
    let at = HashMap::from([("path".to_owned(), Value::String(slug.to_owned()))]);
    store
        .update(&TypeName::from(PAGE_TYPE), id, at)
        .await
        .expect("place the page");
    id
}

fn page_target(id: ObjectId) -> Value {
    Value::String(serde_json::json!({"kind": "page", "id": id.0}).to_string())
}

/// Seed the primary menu with an item for each `(label, page)`; returns the items' ids.
async fn seed_primary(store: &Arc<dyn RhypeStore>, items: &[(&str, ObjectId)]) -> Vec<ObjectId> {
    let create = |ty: &'static str, fields: Vec<(&str, Value)>| {
        let fields = fields.into_iter().map(|(k, v)| (k.to_owned(), v)).collect();
        async move {
            store
                .create(&TypeName::from(ty), fields)
                .await
                .expect("seed the menu")
        }
    };
    let meta = || ("meta", Value::Json(serde_json::json!({})));
    let text = |s: &str| Value::String(s.to_owned());
    let menu = create(
        MENU_TYPE,
        vec![("slug", text("main")), ("name", text("Main")), meta()],
    )
    .await;
    let mut ids = Vec::new();
    for (order, (label, page)) in items.iter().enumerate() {
        let item = create(
            MENU_ITEM_TYPE,
            vec![
                ("label", text(label)),
                ("target", page_target(*page)),
                ("item_order", Value::I32(order as i32)),
                meta(),
            ],
        )
        .await;
        link(store, MENU_ITEM_TYPE, item, "menu", menu).await;
        ids.push(item);
    }
    let location = create(MENU_LOCATION_TYPE, vec![("location", text("primary"))]).await;
    link(store, MENU_LOCATION_TYPE, location, "menu", menu).await;
    ids
}

/// The menu items `html` prints, with their flags.
fn menu(html: &str) -> &str {
    let start = html.find("[year").expect("the probe theme's header");
    let items = &html[start..html.find("</body>").unwrap()];
    let items = &items[items.find(']').unwrap() + 1..];
    items.split('<').next().unwrap()
}

/// A site with a static homepage, a posts page `/blog` and a page `/news`, whose menu lists
/// Home, Blog and News. Returns it started, with the menu items' ids and the posts page
/// setting's; `/news`'s id last.
async fn site() -> (LiveSite, Vec<ObjectId>, ObjectId, ObjectId) {
    let mut site = LiveSite::new().with_theme(probe_theme());
    seed(&site.store).await;
    let home = seed_page_at(&site.store, "home").await;
    let blog = seed_page_at(&site.store, "blog").await;
    let news = seed_page_at(&site.store, "news").await;
    let items = seed_primary(
        &site.store,
        &[("Home", home), ("Blog", blog), ("News", news)],
    )
    .await;
    seed_setting(&site.store, "reading.show_on_front", "\"page\"").await;
    seed_setting(&site.store, "reading.page_on_front", &home.0.to_string()).await;
    let setting = seed_setting(&site.store, "reading.page_for_posts", &blog.0.to_string()).await;
    site.start().await;
    (site, items, setting, news)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_posts_pages_item_is_marked_on_posts_archives_search_and_404() {
    let (site, ..) = site().await;
    for (kind, html) in every_page(&site).await {
        let want = match kind {
            "front page" => "[Home current][Blog][News]",
            "page" | "form result" | "page preview" => "[Home][Blog][News]",
            _ => "[Home][Blog parent][News]",
        };
        assert_eq!(menu(&html), want, "on the {kind}");
    }
    // The list itself: its first page is the item's own, its older ones are under it.
    let list = site.html("/blog").await;
    assert_eq!(menu(&list), "[Home][Blog current][News]");
    let older = site.html("/blog/page/2").await;
    assert_eq!(menu(&older), "[Home][Blog parent][News]");
}

/// With the posts at the front page there is no posts page, whatever the settings still name:
/// no item is anyone's parent, "Home" included.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn without_a_posts_page_no_item_is_marked() {
    let mut site = LiveSite::new().with_theme(probe_theme());
    seed(&site.store).await;
    let blog = seed_page_at(&site.store, "blog").await;
    seed_primary(&site.store, &[("Blog", blog)]).await;
    seed_setting(&site.store, "reading.page_for_posts", &blog.0.to_string()).await;
    site.start().await;
    for (kind, html) in every_page(&site).await {
        assert_eq!(menu(&html), "[Blog]", "on the {kind}");
    }
}

/// A static front page that is unset leaves the post list at `/`, beside the posts page: the
/// list belongs under the posts page there too.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_list_standing_in_for_an_unset_homepage_marks_the_item() {
    let mut site = LiveSite::new().with_theme(probe_theme());
    seed(&site.store).await;
    let blog = seed_page_at(&site.store, "blog").await;
    seed_primary(&site.store, &[("Blog", blog)]).await;
    seed_setting(&site.store, "reading.show_on_front", "\"page\"").await;
    seed_setting(&site.store, "reading.page_for_posts", &blog.0.to_string()).await;
    site.start().await;
    assert_eq!(menu(&site.html("/").await), "[Blog parent]");
    assert_eq!(menu(&site.html("/blog").await), "[Blog current]");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_cached_post_follows_the_setting_and_the_menu() {
    let (site, items, setting, news) = site().await;
    assert_eq!(menu(&site.html("/one").await), "[Home][Blog parent][News]");
    let post = || {
        let files = site.cache_files();
        let mut posts = files
            .into_iter()
            .filter(|(path, _)| path.to_string_lossy().contains("one"));
        let found = posts.next().expect("the post is cached");
        assert!(posts.next().is_none(), "only the post's file");
        found
    };
    let cached = post();
    let shows = |want: &'static str| {
        let site = &site;
        wait_until(want, move || async move {
            (menu(&site.html("/one").await) == want).then_some(())
        })
    };

    // Another posts page.
    let to_news = Value::String(news.0.to_string());
    site.update(SETTING_TYPE, setting, vec![("value", to_news)])
        .await;
    shows("[Home][Blog][News parent]").await;

    // The Blog item now names it too.
    site.update(
        MENU_ITEM_TYPE,
        items[1],
        vec![("target", page_target(news))],
    )
    .await;
    shows("[Home][Blog parent][News parent]").await;

    // The posts page goes away.
    let draft = Value::String(Status::Draft.as_str().to_owned());
    site.update(PAGE_TYPE, news, vec![("status", draft)]).await;
    shows("[Home]").await;

    assert_eq!(cached, post(), "the cached post was not rebuilt");
}
