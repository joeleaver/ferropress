//! The static front page's own address (`reading.page_on_front`) on a live site: it goes to
//! `/`, everything the site builds links the page there, and all of it follows the setting,
//! with nothing recorded and no page rebuilt.

use ferropress_core::{COMMENT_TYPE, PAGE_TYPE};

use super::archives::seed_taxonomy;
use super::live_site::{LiveSite, boot_live, unescape_html};
use super::*;

const MOVED: StatusCode = StatusCode::MOVED_PERMANENTLY;

/// The pages, by id.
struct Pages {
    welcome: u64,
    about: u64,
}

fn paragraph(text: &str, href: Option<&str>) -> serde_json::Value {
    BlockTree::from_blocks(vec![Block {
        uid: "01J0000000000000000000FRNT".to_owned(),
        kind: BlockKind::Paragraph {
            runs: vec![InlineRun {
                text: text.to_owned(),
                marks: Vec::new(),
                href: href.map(str::to_owned),
                new_window: false,
                color: None,
            }],
            align: None,
            font_size: None,
        },
        children: Vec::new(),
        style: None,
    }])
    .to_json_value()
    .expect("block tree serializes")
}

/// One admin call that must succeed; returns the answer's body.
async fn call(
    site: &LiveSite,
    cookie: &str,
    method: &str,
    uri: &str,
    body: serde_json::Value,
) -> serde_json::Value {
    let (code, json) = site.admin(method, uri, cookie, body).await;
    assert!(code.is_success(), "{method} {uri}: {code} {json}");
    json
}

async fn create(
    site: &LiveSite,
    cookie: &str,
    kind: &str,
    slug: &str,
    parent: Option<u64>,
    tree: serde_json::Value,
) -> u64 {
    let mut body = serde_json::json!({
        "title": format!("The {slug}"), "slug": slug, "status": "published", "block_tree": tree,
    });
    if kind == "pages" {
        body["parent"] = serde_json::json!(parent);
    }
    call(site, cookie, "POST", &format!("/admin/api/{kind}"), body).await["id"]
        .as_u64()
        .expect("id")
}

async fn save(site: &LiveSite, cookie: &str, values: serde_json::Value) {
    let body = serde_json::json!({ "values": values });
    call(site, cookie, "PUT", "/admin/api/settings", body).await;
}

async fn show_on_front(site: &LiveSite, cookie: &str, page: u64) {
    let values = serde_json::json!({
        "reading.show_on_front": "page", "reading.page_on_front": page,
    });
    save(site, cookie, values).await;
}

/// A site showing its latest posts, with the pages `/welcome`, `/welcome/team` and `/about`,
/// and the post `/news`, whose text links `/welcome`.
async fn site(dir: &Path) -> (LiveSite, String, Pages) {
    let site = boot_live(dir).await;
    let cookie = site.admin_session("ann").await;
    let text = |t: &str| paragraph(t, None);
    let welcome = create(&site, &cookie, "pages", "welcome", None, text("Come in.")).await;
    create(&site, &cookie, "pages", "team", Some(welcome), text("Us.")).await;
    let about = create(&site, &cookie, "pages", "about", None, text("All of it.")).await;
    let link = paragraph("start here", Some("/welcome#top"));
    create(&site, &cookie, "posts", "news", None, link).await;
    (site, cookie, Pages { welcome, about })
}

/// GET `path` until it answers `status` with `location`.
async fn answers(site: &LiveSite, path: &str, status: StatusCode, location: Option<&str>) {
    let mut last = None;
    for _ in 0..4000 {
        let (code, to, _) = site.visit(path).await;
        if code == status && to.as_deref() == location {
            return;
        }
        last = Some((code, to));
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
    panic!("GET {path}: wanted {status} {location:?}, last {last:?}");
}

/// GET `path` until its page, unescaped, holds every one of `has` and none of `lacks`.
async fn shows(site: &LiveSite, path: &str, has: &[&str], lacks: &[&str]) {
    site.visit_until(path, &format!("{has:?} without {lacks:?}"), |code, body| {
        let body = unescape_html(body);
        code == StatusCode::OK
            && has.iter().all(|h| body.contains(h))
            && !lacks.iter().any(|l| body.contains(l))
    })
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_address_goes_to_the_root_while_the_page_is_the_front_page() {
    let dir = tempfile::tempdir().unwrap();
    let (site, cookie, pages) = site(dir.path()).await;
    answers(&site, "/welcome", StatusCode::OK, None).await;

    show_on_front(&site, &cookie, pages.welcome).await;
    answers(&site, "/welcome", MOVED, Some("/")).await;
    answers(&site, "/welcome/", MOVED, Some("/")).await;
    answers(
        &site,
        "/welcome?utm=a%20b&x=1",
        MOVED,
        Some("/?utm=a%20b&x=1"),
    )
    .await;
    shows(&site, "/", &["Come in."], &[]).await;
    // No browser keeps it: the owner may pick another front page tomorrow.
    let request = Request::builder().uri("/welcome").body(Body::empty());
    let response = router(site.state.clone())
        .oneshot(request.unwrap())
        .await
        .unwrap();
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");

    // Its child pages and its comments feed keep their addresses.
    answers(&site, "/welcome/team", StatusCode::OK, None).await;
    answers(&site, "/welcome/feed", StatusCode::OK, None).await;
    answers(&site, "/about", StatusCode::OK, None).await;

    // Another front page: the old one is back at its address.
    show_on_front(&site, &cookie, pages.about).await;
    answers(&site, "/welcome", StatusCode::OK, None).await;
    answers(&site, "/about", MOVED, Some("/")).await;

    // Unpublished, it is not at `/` (the posts are), so its address is the ordinary 404.
    let draft = HashMap::from([("status".to_owned(), Value::String("draft".to_owned()))]);
    site.store
        .update(&TypeName::from(PAGE_TYPE), ObjectId(pages.about), draft)
        .await
        .unwrap();
    answers(&site, "/about", StatusCode::NOT_FOUND, None).await;

    show_on_front(&site, &cookie, pages.welcome).await;
    answers(&site, "/welcome", MOVED, Some("/")).await;
    save(
        &site,
        &cookie,
        serde_json::json!({ "reading.show_on_front": "posts" }),
    )
    .await;
    answers(&site, "/welcome", StatusCode::OK, None).await;
    assert!(
        site.store
            .scan(&TypeName::from("Redirect"))
            .await
            .unwrap()
            .is_empty(),
        "nothing was recorded"
    );
}

/// Beside a posts page, and with redirects recorded to and from the address, no address loops.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn redirects_and_a_posts_page_never_loop_with_it() {
    let dir = tempfile::tempdir().unwrap();
    let (site, cookie, pages) = site(dir.path()).await;
    save(
        &site,
        &cookie,
        serde_json::json!({
            "reading.show_on_front": "page",
            "reading.page_on_front": pages.welcome,
            "reading.page_for_posts": pages.about,
        }),
    )
    .await;
    let old = serde_json::json!({ "from_path": "/hello", "to_path": "/welcome" });
    call(&site, &cookie, "POST", "/admin/api/redirects", old).await;

    answers(&site, "/hello", MOVED, Some("/welcome")).await;
    answers(&site, "/welcome", MOVED, Some("/")).await;
    answers(&site, "/", StatusCode::OK, None).await;
    shows(&site, "/about", &["The news"], &[]).await;
    answers(&site, "/welcome/page/2", StatusCode::NOT_FOUND, None).await;

    // Renamed, the page's old address follows it, and both end at `/`.
    call(
        &site,
        &cookie,
        "PUT",
        &format!("/admin/api/pages/{}", pages.welcome),
        serde_json::json!({
            "title": "The welcome", "slug": "start", "status": "published", "parent": null,
            "block_tree": paragraph("Come in.", None),
        }),
    )
    .await;
    answers(&site, "/welcome", MOVED, Some("/start")).await;
    answers(&site, "/start", MOVED, Some("/")).await;
    answers(&site, "/", StatusCode::OK, None).await;
}

/// A redirect recorded at the front page's address, and a term archive there, come first.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_recorded_redirect_and_a_term_archive_at_the_address_win() {
    let dir = tempfile::tempdir().unwrap();
    let (site, cookie, pages) = site(dir.path()).await;
    show_on_front(&site, &cookie, pages.welcome).await;
    answers(&site, "/welcome", MOVED, Some("/")).await;
    let recorded = HashMap::from(
        [
            ("from_path", Value::String("/welcome".to_owned())),
            ("to_path", Value::String("/about".to_owned())),
            ("status_code", Value::U32(308)),
        ]
        .map(|(k, v)| (k.to_owned(), v)),
    );
    site.store
        .create(&TypeName::from("Redirect"), recorded)
        .await
        .unwrap();
    answers(
        &site,
        "/welcome",
        StatusCode::PERMANENT_REDIRECT,
        Some("/about"),
    )
    .await;

    // Straight into the store: a save refuses a page at a live archive's address.
    seed_taxonomy(&site.store, "category", true).await;
    let term = serde_json::json!({ "taxonomy": "category", "slug": "fiction", "name": "Fiction" });
    call(&site, &cookie, "POST", "/admin/api/terms", term).await;
    let path = |path: &str| HashMap::from([("path".to_owned(), Value::String(path.to_owned()))]);
    let page = TypeName::from(PAGE_TYPE);
    let id = ObjectId(pages.welcome);
    let set = |to| site.store.update(&page, id, path(to));
    set("start").await.unwrap();
    answers(&site, "/start", MOVED, Some("/")).await;
    set("category/fiction").await.unwrap();
    // Once `/start` is gone, the page's address is the archive's.
    answers(&site, "/start", StatusCode::NOT_FOUND, None).await;
    answers(&site, "/category/fiction", StatusCode::OK, None).await;
    shows(&site, "/category/fiction", &["Fiction"], &["Come in."]).await;
}

/// The menus, the widgets, the comments feed and the links written in a post name the front
/// page at `/`, on pages already cached, and change with the setting alone.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn every_link_to_the_page_follows_the_setting() {
    let dir = tempfile::tempdir().unwrap();
    let (site, cookie, pages) = site(dir.path()).await;
    let named = serde_json::json!({ "name": "Main" });
    let menu = call(&site, &cookie, "POST", "/admin/api/menus", named).await["id"].clone();
    let items = serde_json::json!({ "rev": 0, "items": [
        { "client_id": "w", "label": "MenuWelcome",
          "target": { "kind": "page", "id": pages.welcome } },
        { "client_id": "a", "label": "MenuAbout",
          "target": { "kind": "page", "id": pages.about } },
    ]});
    let items_uri = format!("/admin/api/menus/{menu}/items");
    call(&site, &cookie, "PUT", &items_uri, items).await;
    let bind = serde_json::json!({ "menu_id": menu });
    call(
        &site,
        &cookie,
        "PUT",
        "/admin/api/menus/locations/primary",
        bind,
    )
    .await;
    for (kind, config) in [
        ("pages", serde_json::json!({})),
        ("nav_menu", serde_json::json!({ "menu": menu })),
        ("recent_comments", serde_json::json!({})),
    ] {
        let widget = serde_json::json!({ "area": "sidebar", "kind": kind, "config": config });
        call(&site, &cookie, "POST", "/admin/api/widgets", widget).await;
    }
    let comment = HashMap::from(
        [
            ("status", Value::String("approved".to_owned())),
            ("body", Value::String("Lovely.".to_owned())),
            ("author_name", Value::String("Grace".to_owned())),
            ("created_at", Value::DateTime(1_767_225_600_000)),
            ("meta", Value::Json(serde_json::json!({}))),
            ("page", Value::U64(pages.welcome)),
        ]
        .map(|(k, v)| (k.to_owned(), v)),
    );
    site.store
        .create(&TypeName::from(COMMENT_TYPE), comment)
        .await
        .unwrap();

    // The pages list, the menu widget, the comment and the post's own link, for a page at
    // `href`; the pages list keeps the child page under it either way.
    let links = |slug: &str, href: &str| {
        [
            format!(r#"<li><a href="{href}">The {slug}</a>"#),
            format!(r#"<li><a href="{href}">Menu"#),
        ]
    };
    let team = r#"<ul><li><a href="/welcome/team">The team</a></li></ul>"#;
    let own = links("welcome", "/welcome");
    let root = links("welcome", "/");
    let (own_text, root_text) = (r#"href="/welcome#top""#, r##"href="/#top""##);
    let comment_at = |href: &str| format!(r##"on <a href="{href}#fp-comments">The welcome</a>"##);
    let feed_at = |href: &str| format!("{href}#fp-comments");

    // `/news` is cached here, and never rebuilt below.
    shows(
        &site,
        "/news",
        &[&own[0], &own[1], team, own_text, &comment_at("/welcome")],
        &[&root[0], &root[1], root_text],
    )
    .await;
    shows(&site, "/comments/feed", &[&feed_at("/welcome")], &[]).await;

    show_on_front(&site, &cookie, pages.welcome).await;
    shows(
        &site,
        "/news",
        &[&root[0], &root[1], team, root_text, &comment_at("/")],
        &[&own[0], &own[1], own_text, r#"href="/welcome""#],
    )
    .await;
    let comments = site.visit("/comments/feed").await.2;
    assert!(
        !comments.contains("/welcome#") && comments.contains("/#fp-comments"),
        "{comments}"
    );
    let feed = site.visit("/feed.xml").await.2;
    assert!(
        !feed.contains("/welcome#top") && feed.contains("/#top"),
        "{feed}"
    );
    let sitemap = site.visit("/sitemap.xml").await.2;
    assert!(!sitemap.contains("/welcome<"), "{sitemap}");

    // The menu's item is the current one at `/`, and only there.
    let current = |html: &str| {
        let html = unescape_html(html);
        html.split("<a ")
            .filter(|a| a.contains("aria-current=\"page\""))
            .filter_map(|a| {
                a.split_once("Menu")
                    .map(|(tag, _)| tag.contains(r#"href="/""#))
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(current(&site.visit("/").await.2), [true]);
    assert_eq!(current(&site.visit("/news").await.2), [false; 0]);

    // The editor shows what the site does, and the picker still finds the page by its path.
    let detail = call(
        &site,
        &cookie,
        "GET",
        &format!("/admin/api/menus/{menu}"),
        serde_json::Value::Null,
    )
    .await;
    assert_eq!(detail["items"][0]["resolved"]["href"], "/", "{detail}");
    assert_eq!(detail["items"][1]["resolved"]["href"], "/about", "{detail}");
    let found = call(
        &site,
        &cookie,
        "GET",
        "/admin/api/menus/link-candidates?q=%2Fwelcome",
        serde_json::Value::Null,
    )
    .await;
    let hrefs: Vec<_> = found["pages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["href"].as_str().unwrap())
        .collect();
    assert_eq!(hrefs, ["/welcome/team", "/"], "{found}");

    // Another front page: the old one's links are its own again, the new one's are `/`.
    show_on_front(&site, &cookie, pages.about).await;
    let about = links("about", "/");
    shows(
        &site,
        "/news",
        &[&own[0], &own[1], &about[0], &about[1], own_text],
        &[&root[0], r#"href="/about""#],
    )
    .await;
    let comments = site.visit("/comments/feed").await.2;
    assert!(comments.contains("/welcome#fp-comments"), "{comments}");
}
