//! Date archives and the archive/comment feeds through the real router: what each new URL
//! serves, the trailing-slash and `/page/1` spellings, and which route wins a shared address.

use ferropress_core::{COMMENT_TYPE, SETTING_TYPE};

use super::archives::{seed_taxonomy, seed_term_in};
use super::live_site::{boot_live_over, listed_posts, older_page_link};
use super::redirects::seed_redirect;
use super::*;

/// 2024-03-15T12:00Z, 2024-03-20T12:00Z and 2024-04-02T12:00Z.
pub(super) const MAR_15: i64 = 1_710_504_000_000;
const MAR_20: i64 = 1_710_936_000_000;
const APR_02: i64 = 1_712_059_200_000;
/// 2024-05-10T12:00Z and 2024-06-01T12:00Z.
const MAY_10: i64 = 1_715_342_400_000;
const JUN_01: i64 = 1_717_243_200_000;

/// Seed a published post titled `title`, published at `at` (millis), linked to `terms`.
pub(super) async fn seed_dated(
    store: &Arc<dyn RhypeStore>,
    slug: &str,
    title: &str,
    at: i64,
    terms: &[ObjectId],
) -> ObjectId {
    let id = seed_post(store, slug, Status::Published).await;
    let mut patch: HashMap<String, Value> = HashMap::new();
    patch.insert("title".to_owned(), Value::String(title.to_owned()));
    patch.insert("published_at".to_owned(), Value::DateTime(at));
    store
        .update(&TypeName::from(POST_TYPE), id, patch)
        .await
        .expect("date the post");
    for term in terms {
        link_term(store, id, *term).await;
    }
    id
}

/// Seed an approved guest comment on `post`.
async fn seed_comment(store: &Arc<dyn RhypeStore>, post: ObjectId, name: &str, body: &str) {
    let mut c: HashMap<String, Value> = HashMap::new();
    c.insert("status".to_owned(), Value::String("approved".to_owned()));
    c.insert("body".to_owned(), Value::String(body.to_owned()));
    c.insert("plaintext".to_owned(), Value::String(body.to_owned()));
    c.insert("author_name".to_owned(), Value::String(name.to_owned()));
    c.insert("created_at".to_owned(), Value::DateTime(APR_02));
    c.insert("meta".to_owned(), Value::Json(serde_json::json!({})));
    let id = store
        .create(&TypeName::from(COMMENT_TYPE), c)
        .await
        .expect("seed comment");
    let edge = Edge {
        type_name: TypeName::from(COMMENT_TYPE),
        id,
        field: "post".to_owned(),
    };
    store
        .link(&edge, post, HashMap::new())
        .await
        .expect("link comment");
}

fn row(slug: &str, title: &str) -> (String, String) {
    (format!("/{slug}"), title.to_owned())
}

/// Each `<item>`'s title in an RSS document (which must parse).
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

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn date_archives_serve_each_period_paged_with_canonical_spellings() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let store: Arc<dyn RhypeStore> =
        Arc::new(EmbeddedStore::open_in_memory().expect("open in-memory store"));
    seed_dated(&store, "ides", "Ides", MAR_15, &[]).await;
    seed_dated(&store, "equinox", "Equinox", MAR_20, &[]).await;
    seed_dated(&store, "april", "April", APR_02, &[]).await;
    let site = boot_live_over(tmp.path(), store).await;

    let (status, _, body) = site.visit("/2024/").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        listed_posts(&body),
        vec![
            row("april", "April"),
            row("equinox", "Equinox"),
            row("ides", "Ides")
        ]
    );
    let (status, _, body) = site.visit("/2024/03").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body.contains("March 2024"), "the period heading: {body}");
    assert_eq!(
        listed_posts(&body),
        vec![row("equinox", "Equinox"), row("ides", "Ides")]
    );
    let (status, _, body) = site.visit("/2024/03/20").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(listed_posts(&body), vec![row("equinox", "Equinox")]);

    for missing in ["/2024/05", "/2023", "/2024/3", "/2024/02/30"] {
        let (status, _, _) = site.visit(missing).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{missing}");
    }

    // Paging, at two per page: a live settings write evicts the cached archives.
    let mut setting: HashMap<String, Value> = HashMap::new();
    setting.insert(
        "key".to_owned(),
        Value::String("reading.posts_per_page".to_owned()),
    );
    setting.insert("value".to_owned(), Value::String("2".to_owned()));
    setting.insert("autoload".to_owned(), Value::Bool(true));
    site.store
        .create(&TypeName::from(SETTING_TYPE), setting)
        .await
        .expect("write the setting");
    let body = site
        .visit_until("/2024", "the second page", |status, body| {
            status == StatusCode::OK && older_page_link(body).is_some()
        })
        .await;
    assert_eq!(older_page_link(&body).as_deref(), Some("/2024/page/2"));
    let (status, _, body) = site.visit("/2024/page/2").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(listed_posts(&body), vec![row("ides", "Ides")]);
    let (status, location, _) = site.visit("/2024/03/page/1").await;
    assert_eq!(status, StatusCode::MOVED_PERMANENTLY);
    assert_eq!(location.as_deref(), Some("/2024/03"));
    // No `/page/1` redirect for a period with nothing in it.
    let (status, location, _) = site.visit("/2024/05/page/1").await;
    assert_eq!((status, location), (StatusCode::NOT_FOUND, None));

    // A post published while the site runs reaches its period through the change feed
    // (the live content index decides which periods exist), and leaves it when re-dated.
    let june = seed_dated(&site.store, "june", "June", JUN_01, &[]).await;
    site.visit_until("/2024/06", "the June post", |status, body| {
        status == StatusCode::OK && body.contains("June")
    })
    .await;
    let mut patch: HashMap<String, Value> = HashMap::new();
    patch.insert("published_at".to_owned(), Value::DateTime(MAY_10));
    site.store
        .update(&TypeName::from(POST_TYPE), june, patch)
        .await
        .expect("re-date the post");
    // May was empty: only the index (not a cache eviction) can make it serve.
    site.visit_until("/2024/05", "the re-dated post", |status, body| {
        status == StatusCode::OK && body.contains("June")
    })
    .await;
    let (status, _, _) = site.visit("/2024/06").await;
    assert_eq!(status, StatusCode::NOT_FOUND, "June is empty again");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn content_and_redirects_win_over_date_archives_and_the_toggle_turns_them_off() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let store: Arc<dyn RhypeStore> =
        Arc::new(EmbeddedStore::open_in_memory().expect("open in-memory store"));
    seed_dated(&store, "ides", "Ides", MAR_15, &[]).await;
    seed_dated(&store, "2024", "A post slugged 2024", APR_02, &[]).await;
    seed_redirect(&store, "/2024/03/15", "/ides").await;
    seed_redirect(&store, "/2024/03/page/1", "/kept").await;
    let site = boot_live_over(tmp.path(), store).await;

    let (status, _, body) = site.visit("/2024").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body.contains("A post slugged 2024"), "the post keeps /2024");
    assert!(
        listed_posts(&body).is_empty(),
        "no archive at /2024: {body}"
    );
    let (status, location, _) = site.visit("/2024/03/15").await;
    assert_eq!(status, StatusCode::MOVED_PERMANENTLY, "the redirect wins");
    assert_eq!(location.as_deref(), Some("/ides"));
    let (status, _, _) = site.visit("/2024/03").await;
    assert_eq!(status, StatusCode::OK, "nothing else lives at /2024/03");
    let (status, location, _) = site.visit("/2024/03/page/1").await;
    assert_eq!(
        (status, location.as_deref()),
        (StatusCode::MOVED_PERMANENTLY, Some("/kept")),
        "a recorded redirect outranks the date archive's page-1 normalization"
    );

    let mut settings = site.state.settings.current().as_ref().clone();
    settings.date_archives = false;
    site.state.settings.set(settings);
    let (status, _, _) = site.visit("/2024/03").await;
    assert_eq!(status, StatusCode::NOT_FOUND, "off means off");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn term_and_comment_feeds_serve_at_their_archive_urls() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let store: Arc<dyn RhypeStore> =
        Arc::new(EmbeddedStore::open_in_memory().expect("open in-memory store"));
    let category = seed_taxonomy(&store, "category", true).await;
    let tag = seed_taxonomy(&store, "tag", false).await;
    let fiction = seed_term_in(&store, category, "fiction", "Fiction").await;
    let rust = seed_term_in(&store, tag, "rust", "Rust").await;
    let ides = seed_dated(&store, "ides", "Ides", MAR_15, &[fiction]).await;
    seed_dated(&store, "equinox", "Equinox", MAR_20, &[fiction, rust]).await;
    seed_dated(&store, "april", "April", APR_02, &[]).await;
    seed_comment(&store, ides, "Ada", "Lovely").await;
    // A stale redirect at a feed's address never shadows the live feed.
    seed_redirect(&store, "/tag/rust/feed", "/elsewhere").await;
    let site = boot_live_over(tmp.path(), store).await;

    let (status, _, body) = site.visit("/category/fiction/feed/").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(rss_titles(&body), vec!["Equinox", "Ides"]);
    let (status, _, body) = site.visit("/tag/rust/feed").await;
    assert_eq!(status, StatusCode::OK, "the feed, not the redirect: {body}");
    assert_eq!(rss_titles(&body), vec!["Equinox"]);
    let (status, _, body) = site.visit("/tag/rust/feed/atom").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let doc = roxmltree::Document::parse(&body).expect("well-formed Atom");
    assert_eq!(doc.root_element().tag_name().name(), "feed");
    let (status, _, _) = site.visit("/category/poetry/feed").await;
    assert_eq!(status, StatusCode::NOT_FOUND, "no such term, no feed");

    let (status, _, body) = site.visit("/comments/feed/").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(rss_titles(&body), vec!["Comment on Ides by Ada"]);
    let (status, _, body) = site.visit("/comments/feed/atom").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body.contains("<name>Ada</name>"), "{body}");

    // The archive advertises its feed, and every page the comments feed.
    let (_, _, body) = site.visit("/category/fiction").await;
    assert!(
        body.contains("&#x2f;category&#x2f;fiction&#x2f;feed\""),
        "the archive's feed link: {body}"
    );
    assert!(body.contains("href=\"/comments/feed\""), "{body}");
}
