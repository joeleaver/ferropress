//! Author archives through the real router on a live site: what `/author/{slug}` lists, its
//! pages and feeds, which route wins a shared address, the byline link, and how the archive
//! follows a rename, a reassignment, an unpublish and the toggle.

use ferropress_core::{PAGE_TYPE, SETTING_TYPE};

use super::date_archives::{MAR_15, seed_dated};
use super::live_site::{boot_live_over, listed_posts, older_page_link};
use super::redirects::seed_redirect;
use super::*;

/// 2024-03-20T12:00Z and 2024-04-02T12:00Z.
const MAR_20: i64 = 1_710_936_000_000;
const APR_02: i64 = 1_712_059_200_000;

/// Seed a user named `name` whose author slug is `slug`.
async fn seed_author(store: &Arc<dyn RhypeStore>, login: &str, name: &str, slug: &str) -> ObjectId {
    let mut f: HashMap<String, Value> = HashMap::new();
    f.insert("uuid".to_owned(), Value::String(format!("uuid-{login}")));
    f.insert("slug".to_owned(), Value::String(login.to_owned()));
    f.insert("display_name".to_owned(), Value::String(name.to_owned()));
    f.insert("author_slug".to_owned(), Value::String(slug.to_owned()));
    store
        .create(&TypeName::from(USER_TYPE), f)
        .await
        .expect("seed user")
}

/// Make `user` the author of `post`, as the admin save does: the link, then a scalar write
/// (a link alone is eventless on the change feed).
async fn set_author(store: &Arc<dyn RhypeStore>, post: ObjectId, user: ObjectId) {
    let edge = Edge {
        type_name: TypeName::from(POST_TYPE),
        id: post,
        field: "author".to_owned(),
    };
    for (old, _) in store.get_links(&edge).await.expect("read the author") {
        store
            .unlink(&edge, old)
            .await
            .expect("unlink the old author");
    }
    store
        .link(&edge, user, HashMap::new())
        .await
        .expect("link the author");
    let patch = HashMap::from([(
        "updated_at".to_owned(),
        Value::DateTime(ferropress_core::value::now_millis()),
    )]);
    store
        .update(&TypeName::from(POST_TYPE), post, patch)
        .await
        .expect("touch the post");
}

/// Seed a published post by `user`.
async fn seed_by(
    store: &Arc<dyn RhypeStore>,
    slug: &str,
    title: &str,
    at: i64,
    user: ObjectId,
) -> ObjectId {
    let id = seed_dated(store, slug, title, at, &[]).await;
    set_author(store, id, user).await;
    id
}

async fn write_setting(store: &Arc<dyn RhypeStore>, key: &str, value: &str) {
    let mut setting: HashMap<String, Value> = HashMap::new();
    setting.insert("key".to_owned(), Value::String(key.to_owned()));
    setting.insert("value".to_owned(), Value::String(value.to_owned()));
    setting.insert("autoload".to_owned(), Value::Bool(true));
    store
        .create(&TypeName::from(SETTING_TYPE), setting)
        .await
        .expect("write the setting");
}

fn row(slug: &str, title: &str) -> (String, String) {
    (format!("/{slug}"), title.to_owned())
}

/// The `<title>` of each RSS `<item>` (the document must parse).
fn rss_titles(xml: &str) -> Vec<String> {
    let doc = roxmltree::Document::parse(xml).expect("well-formed RSS");
    assert_eq!(doc.root_element().tag_name().name(), "rss");
    doc.descendants()
        .filter(|n| n.has_tag_name("item"))
        .filter_map(|item| {
            item.children()
                .find(|c| c.tag_name().name() == "title")
                .and_then(|c| c.text())
                .map(str::to_owned)
        })
        .collect()
}

/// The escaped `href` the built-in theme writes for `path`.
fn escaped(path: &str) -> String {
    path.replace('/', "&#x2f;")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn each_author_has_an_archive_paged_with_feeds_and_bylines_link_to_it() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let store: Arc<dyn RhypeStore> =
        Arc::new(EmbeddedStore::open_in_memory().expect("open in-memory store"));
    let ada = seed_author(&store, "ada", "Ada Lovelace", "ada-lovelace").await;
    let grace = seed_author(&store, "grace", "Grace Hopper", "grace-hopper").await;
    seed_author(&store, "idle", "Idle Writer", "idle-writer").await;
    seed_by(&store, "engine", "Engine", MAR_15, ada).await;
    seed_by(&store, "notes", "Notes", APR_02, ada).await;
    seed_by(&store, "cobol", "Cobol", MAR_20, grace).await;
    // A draft is never listed, nor counted.
    let draft = seed_post(&store, "draft", Status::Draft).await;
    set_author(&store, draft, ada).await;
    let site = boot_live_over(tmp.path(), store).await;

    let (status, _, body) = site.visit("/author/ada-lovelace").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body.contains("Ada Lovelace"), "the author's name: {body}");
    assert_eq!(
        listed_posts(&body),
        vec![row("notes", "Notes"), row("engine", "Engine")]
    );
    assert!(
        body.contains(&format!("{}\"", escaped("/author/ada-lovelace/feed"))),
        "the archive advertises its feed: {body}"
    );
    let (status, _, body) = site.visit("/author/grace-hopper/").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(listed_posts(&body), vec![row("cobol", "Cobol")]);

    // An author with no published posts, an unknown slug, a login and a stray segment: 404s.
    for missing in [
        "/author/idle-writer",
        "/author/nobody",
        "/author/ada",
        "/author/ada-lovelace/extra",
        "/author/",
        "/author/ada-lovelace/page/2",
    ] {
        let (status, _, _) = site.visit(missing).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{missing}");
    }

    // Bylines link to the archive: on the single, and on a listing's rows.
    let (_, _, single) = site.visit("/engine").await;
    assert!(
        single.contains(&format!(
            "href=\"{}\" rel=\"author\">Ada Lovelace</a>",
            escaped("/author/ada-lovelace")
        )),
        "{single}"
    );
    let (_, _, front) = site.visit("/").await;
    assert!(
        front.contains(&format!(
            "href=\"{}\" rel=\"author\">Grace Hopper</a>",
            escaped("/author/grace-hopper")
        )),
        "{front}"
    );

    // The feeds list the author's posts alone, newest first.
    let (status, _, xml) = site.visit("/author/ada-lovelace/feed").await;
    assert_eq!(status, StatusCode::OK, "{xml}");
    assert_eq!(rss_titles(&xml), vec!["Notes", "Engine"]);
    assert!(
        xml.contains("Ada Lovelace"),
        "the channel names the author: {xml}"
    );
    let (status, _, xml) = site.visit("/author/ada-lovelace/feed/atom/").await;
    assert_eq!(status, StatusCode::OK, "{xml}");
    let doc = roxmltree::Document::parse(&xml).expect("well-formed Atom");
    assert_eq!(doc.root_element().tag_name().name(), "feed");
    for missing in ["/author/idle-writer/feed", "/author/nobody/feed"] {
        let (status, _, _) = site.visit(missing).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{missing}");
    }

    // Paging, at one per page: the settings write evicts the cached archive.
    write_setting(&site.store, "reading.posts_per_page", "1").await;
    let body = site
        .visit_until("/author/ada-lovelace", "a second page", |status, body| {
            status == StatusCode::OK && older_page_link(body).is_some()
        })
        .await;
    assert_eq!(
        older_page_link(&body).as_deref(),
        Some("/author/ada-lovelace/page/2")
    );
    let (status, _, body) = site.visit("/author/ada-lovelace/page/2").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(listed_posts(&body), vec![row("engine", "Engine")]);
    let (status, _, _) = site.visit("/author/ada-lovelace/page/3").await;
    assert_eq!(status, StatusCode::NOT_FOUND, "past the last page");
    let (status, location, _) = site.visit("/author/ada-lovelace/page/1?utm=x").await;
    assert_eq!(status, StatusCode::MOVED_PERMANENTLY);
    assert_eq!(location.as_deref(), Some("/author/ada-lovelace?utm=x"));
    let (status, location, _) = site.visit("/author/idle-writer/page/1").await;
    assert_eq!(
        (status, location),
        (StatusCode::NOT_FOUND, None),
        "no `/page/1` redirect for an author without an archive"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_archive_follows_renames_reassignments_unpublishing_and_the_toggle() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let store: Arc<dyn RhypeStore> =
        Arc::new(EmbeddedStore::open_in_memory().expect("open in-memory store"));
    let ada = seed_author(&store, "ada", "Ada Lovelace", "ada-lovelace").await;
    let grace = seed_author(&store, "grace", "Grace Hopper", "grace-hopper").await;
    let engine = seed_by(&store, "engine", "Engine", MAR_15, ada).await;
    let cobol = seed_by(&store, "cobol", "Cobol", MAR_20, grace).await;
    let site = boot_live_over(tmp.path(), store).await;
    let (status, _, _) = site.visit("/author/ada-lovelace").await;
    assert_eq!(status, StatusCode::OK, "cached once before the changes");
    let (_, _, xml) = site.visit("/author/grace-hopper/feed").await;
    assert_eq!(rss_titles(&xml), vec!["Cobol"], "the feed cached too");

    // A rename shows at once in the heading; the address stays.
    let patch = HashMap::from([(
        "display_name".to_owned(),
        Value::String("Augusta Ada King".to_owned()),
    )]);
    site.store
        .update(&TypeName::from(USER_TYPE), ada, patch)
        .await
        .expect("rename");
    site.visit_until("/author/ada-lovelace", "the new name", |status, body| {
        status == StatusCode::OK && body.contains("Augusta Ada King")
    })
    .await;

    // A post handed to another author moves archives, and an author left with none has none.
    set_author(&site.store, engine, grace).await;
    site.visit_until(
        "/author/grace-hopper",
        "the reassigned post",
        |status, body| status == StatusCode::OK && listed_posts(body).len() == 2,
    )
    .await;
    site.visit_until("/author/ada-lovelace", "a 404", |status, _| {
        status == StatusCode::NOT_FOUND
    })
    .await;
    site.visit_until(
        "/author/grace-hopper/feed",
        "the feed's two posts",
        |status, xml| status == StatusCode::OK && rss_titles(xml) == vec!["Cobol", "Engine"],
    )
    .await;
    let (_, _, single) = site.visit("/engine").await;
    assert!(
        single.contains(&escaped("/author/grace-hopper")),
        "the byline follows: {single}"
    );

    // Unpublishing leaves the archive.
    let patch = HashMap::from([(
        "status".to_owned(),
        Value::String(Status::Draft.as_str().to_owned()),
    )]);
    site.store
        .update(&TypeName::from(POST_TYPE), cobol, patch)
        .await
        .expect("unpublish");
    site.visit_until("/author/grace-hopper", "one post", |status, body| {
        status == StatusCode::OK && listed_posts(body) == vec![row("engine", "Engine")]
    })
    .await;
    site.visit_until(
        "/author/grace-hopper/feed",
        "the feed's one post",
        |status, xml| status == StatusCode::OK && rss_titles(xml) == vec!["Engine"],
    )
    .await;

    // Off: no archive, no feed, and no byline link.
    write_setting(&site.store, "reading.author_archives", "false").await;
    site.visit_until("/author/grace-hopper", "a 404", |status, _| {
        status == StatusCode::NOT_FOUND
    })
    .await;
    let (status, _, _) = site.visit("/author/grace-hopper/feed").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (_, _, single) = site.visit("/engine").await;
    assert!(!single.contains("rel=\"author\""), "{single}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn content_and_redirects_win_over_author_archives() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let store: Arc<dyn RhypeStore> =
        Arc::new(EmbeddedStore::open_in_memory().expect("open in-memory store"));
    let ada = seed_author(&store, "ada", "Ada Lovelace", "ada-lovelace").await;
    let grace = seed_author(&store, "grace", "Grace Hopper", "grace-hopper").await;
    seed_by(&store, "engine", "Engine", MAR_15, ada).await;
    seed_by(&store, "cobol", "Cobol", MAR_20, grace).await;
    seed_page_at(&store, "author/ada-lovelace", "A page at that address").await;
    seed_redirect(&store, "/author/grace-hopper", "/elsewhere").await;
    seed_redirect(&store, "/author/grace-hopper/feed", "/elsewhere-feed").await;
    let site = boot_live_over(tmp.path(), store).await;

    let (status, _, body) = site.visit("/author/ada-lovelace").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(
        body.contains("A page at that address"),
        "the page wins: {body}"
    );
    assert!(listed_posts(&body).is_empty(), "{body}");
    // A shadowed archive serves no feed either: the address is the page's own
    // comments feed (#289), as everything at the page's address is the page's.
    let (status, _, body) = site.visit("/author/ada-lovelace/feed").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(
        body.contains("<title>Comments on: A page at that address</title>"),
        "the page's comments feed, not the author's posts: {body}"
    );

    let (status, location, _) = site.visit("/author/grace-hopper").await;
    assert_eq!(
        (status, location.as_deref()),
        (StatusCode::MOVED_PERMANENTLY, Some("/elsewhere")),
        "the redirect wins"
    );
    let (status, location, _) = site.visit("/author/grace-hopper/feed").await;
    assert_eq!(
        (status, location.as_deref()),
        (StatusCode::MOVED_PERMANENTLY, Some("/elsewhere-feed"))
    );
}

/// Seed a published page at the materialized `path`.
async fn seed_page_at(store: &Arc<dyn RhypeStore>, path: &str, title: &str) {
    let slug = path.rsplit('/').next().unwrap_or(path);
    let mut fields: HashMap<String, Value> = HashMap::new();
    fields.insert("slug".to_owned(), Value::String(slug.to_owned()));
    fields.insert("path".to_owned(), Value::String(path.to_owned()));
    fields.insert("title".to_owned(), Value::String(title.to_owned()));
    fields.insert(
        "status".to_owned(),
        Value::String(Status::Published.as_str().to_owned()),
    );
    fields.insert(
        "block_tree".to_owned(),
        Value::Json(paragraph_block_tree_json()),
    );
    store
        .create(&TypeName::from(PAGE_TYPE), fields)
        .await
        .expect("seed page");
}
