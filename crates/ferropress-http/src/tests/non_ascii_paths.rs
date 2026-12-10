//! Non-ASCII slugs through the real router: a post, a page and a term archive slugged in
//! accented Latin or CJK are reached by the percent-encoded URL a browser sends (either case of
//! hex digit) and by raw UTF-8; every link the site generates to them is percent-encoded once
//! and leads back to them; and the paths no stored path can equal (an encoded `/`, bad UTF-8,
//! a control character, a dot segment, a double-encoded escape) are not found. The canonical
//! form is `ferropress_core::url`'s `request_path` module.

use super::archives::{seed_taxonomy, seed_term_in};
use super::live_site::{LiveSite, boot_live_over, unescape_html};
use super::*;
use ferropress_core::PAGE_TYPE;

const ACCENTED: &str = "café-ünïcödé";
const ACCENTED_URL: &str = "/caf%C3%A9-%C3%BCn%C3%AFc%C3%B6d%C3%A9";
const CJK: &str = "日本語";
const CJK_URL: &str = "/%E6%97%A5%E6%9C%AC%E8%AA%9E";

/// Seed a published page at the materialized `path` (its last segment is its slug).
async fn seed_page_at(store: &Arc<dyn RhypeStore>, path: &str, title: &str) -> ObjectId {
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
        .expect("seed page")
}

/// A live site holding a post slugged [`ACCENTED`] in the category `café`, a page at
/// [`CJK`], a nested page `about/チーム`, and an ASCII page at `about/team`.
async fn site(dir: &Path) -> LiveSite {
    let store: Arc<dyn RhypeStore> =
        Arc::new(EmbeddedStore::open_in_memory().expect("open in-memory store"));
    let category = seed_taxonomy(&store, "category", true).await;
    let cafe = seed_term_in(&store, category, "café", "Café").await;
    let post = seed_post(&store, ACCENTED, Status::Published).await;
    link_term(&store, post, cafe).await;
    seed_page_at(&store, CJK, "Japanese").await;
    seed_page_at(&store, "about", "About").await;
    seed_page_at(&store, "about/team", "Team").await;
    seed_page_at(&store, "about/チーム", "チーム").await;
    boot_live_over(dir, store).await
}

/// The status `path` answers with.
async fn status_of(site: &LiveSite, path: &str) -> StatusCode {
    site.visit(path).await.0
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_non_ascii_slug_is_reached_encoded_in_either_case_and_raw() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let site = site(tmp.path()).await;

    for path in [
        ACCENTED_URL.to_owned(),
        ACCENTED_URL.to_lowercase(),
        format!("{ACCENTED_URL}/"),
        format!("/{ACCENTED}"),
    ] {
        let (status, _, body) = site.visit(&path).await;
        assert_eq!(status, StatusCode::OK, "{path}: {body}");
        assert!(body.contains(PARAGRAPH_TEXT), "{path}: {body}");
    }
    for path in [CJK_URL.to_owned(), format!("/{CJK}")] {
        let (status, _, body) = site.visit(&path).await;
        assert_eq!(status, StatusCode::OK, "{path}: {body}");
        assert!(body.contains("Japanese"), "{path}: {body}");
    }
    // A nested page whose last segment is CJK.
    let (status, _, body) = site.visit("/about/%E3%83%81%E3%83%BC%E3%83%A0").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    // A term archive slugged `café`, and its `/page/1` sending the browser to it encoded.
    let (status, _, body) = site.visit("/category/caf%C3%A9").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body.contains("Café"), "{body}");
    let (status, location, _) = site.visit("/category/caf%c3%a9/page/1").await;
    assert_eq!(status, StatusCode::MOVED_PERMANENTLY);
    assert_eq!(location.as_deref(), Some("/category/caf%C3%A9"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn paths_no_stored_path_can_equal_are_not_found() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let site = site(tmp.path()).await;
    assert_eq!(status_of(&site, "/about/team").await, StatusCode::OK);

    for path in [
        // An encoded `/` is data inside a segment, never a separator (either case).
        "/about%2Fteam",
        "/about%2fteam",
        // Double-encoded: the literal text `%C3%A9`, which no slug written `é` equals.
        "/caf%25C3%25A9-%25C3%25BCn%25C3%25AFc%25C3%25B6d%25C3%25A9",
        // Escapes that aren't UTF-8.
        "/caf%E9-%FCn%EFc%F6d%E9",
        "/a%FF",
        // Control characters and dot segments.
        "/about%00",
        "/about/%2E%2E/about",
        "/about/%2e/team",
    ] {
        let (status, _, body) = site.visit(path).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{path}");
        assert!(
            body.contains(ferropress_serve::NOT_FOUND_TITLE),
            "{path}: the themed not-found page"
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_redirect_from_a_non_ascii_path_matches_like_content_and_sends_it_encoded() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let store: Arc<dyn RhypeStore> =
        Arc::new(EmbeddedStore::open_in_memory().expect("open in-memory store"));
    seed_post(&store, ACCENTED, Status::Published).await;
    super::redirects::seed_redirect(&store, "/vieux-café", &format!("/{ACCENTED}")).await;
    super::redirects::seed_redirect(&store, "/a/b", "/elsewhere").await;
    let site = boot_live_over(tmp.path(), store).await;

    for path in ["/vieux-caf%C3%A9", "/vieux-caf%c3%a9", "/vieux-café"] {
        let (status, location, _) = site.visit(path).await;
        assert_eq!(status, StatusCode::MOVED_PERMANENTLY, "{path}");
        assert_eq!(location.as_deref(), Some(ACCENTED_URL), "{path}");
        // ...and the Location it sends reaches the post.
        assert_eq!(status_of(&site, ACCENTED_URL).await, StatusCode::OK);
    }
    // An encoded `/` matches no redirect either: the tables key requests as content does.
    assert_eq!(status_of(&site, "/a%2Fb").await, StatusCode::NOT_FOUND);
    assert_eq!(
        status_of(&site, "/a/b").await,
        StatusCode::MOVED_PERMANENTLY
    );
}

/// Every `href="…"` value in `body` that starts with `prefix`, as a browser reads it: templates
/// HTML-escape attribute values (`/` becomes `&#x2f;`), so each is unescaped first.
fn hrefs_starting(body: &str, prefix: &str) -> Vec<String> {
    body.split("href=\"")
        .skip(1)
        .filter_map(|rest| rest.split_once('"'))
        .map(|(href, _)| unescape_html(href))
        .filter(|href| href.starts_with(prefix))
        .collect()
}

/// The `<link rel="canonical">` href of `body`, unescaped.
fn canonical_of(body: &str) -> Option<String> {
    let (_, rest) = body.split_once("<link rel=\"canonical\" href=\"")?;
    rest.split_once('"').map(|(href, _)| unescape_html(href))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn every_link_to_a_non_ascii_path_is_encoded_and_leads_back_to_it() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let site = site(tmp.path()).await;
    let archive_url = "/category/caf%C3%A9";

    // The front page lists the post by its encoded permalink.
    let (status, _, front) = site.visit("/").await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        hrefs_starting(&front, "/caf").contains(&ACCENTED_URL.to_owned()),
        "{front}"
    );

    // The post page: its canonical and its category link, both encoded.
    let (_, _, post) = site.visit(ACCENTED_URL).await;
    assert_eq!(canonical_of(&post).as_deref(), Some(ACCENTED_URL), "{post}");
    assert!(
        hrefs_starting(&post, "/category/").contains(&archive_url.to_owned()),
        "{post}"
    );

    // The archive: its canonical, its feeds and its listing, all encoded.
    let (_, _, archive) = site.visit(archive_url).await;
    assert_eq!(
        canonical_of(&archive).as_deref(),
        Some(archive_url),
        "{archive}"
    );
    let feeds = hrefs_starting(&archive, &format!("{archive_url}/feed"));
    assert_eq!(
        feeds,
        [
            format!("{archive_url}/feed"),
            format!("{archive_url}/feed/atom")
        ],
        "{archive}"
    );
    assert!(hrefs_starting(&archive, "/caf").contains(&ACCENTED_URL.to_owned()));

    // Not one generated link to these paths is left unencoded...
    for body in [&front, &post, &archive] {
        assert!(hrefs_starting(body, "/caf\u{e9}").is_empty(), "{body}");
        assert!(
            hrefs_starting(body, "/category/caf\u{e9}").is_empty(),
            "{body}"
        );
    }
    // ...and every one of them answers.
    for href in [ACCENTED_URL, archive_url]
        .into_iter()
        .map(str::to_owned)
        .chain(feeds)
    {
        assert_eq!(status_of(&site, &href).await, StatusCode::OK, "{href}");
    }

    // The site feed links the post by its encoded absolute URL.
    let (_, _, rss) = site.visit("/feed.xml").await;
    assert!(rss.contains(&format!("{ACCENTED_URL}</link>")), "{rss}");
    let (_, _, term_rss) = site.visit(&format!("{archive_url}/feed")).await;
    assert!(
        term_rss.contains(&format!("{archive_url}</link>")),
        "{term_rss}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_comments_api_finds_the_page_by_its_encoded_path() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let site = site(tmp.path()).await;
    // The island sends `location.pathname`, trimmed: percent-encoded by the browser.
    let encoded = ACCENTED_URL.trim_start_matches('/');
    for slug in [encoded.to_owned(), encoded.to_lowercase()] {
        let query = format!("/api/comments?slug={}", slug.replace('%', "%25"));
        let (status, _, body) = site.visit(&query).await;
        assert_eq!(status, StatusCode::OK, "{slug}: {body}");
        assert_eq!(body, "[]");
    }
    // A nested CJK page, and a path no page can be served at.
    let (status, _, _) = site
        .visit("/api/comments?slug=about%2F%25E3%2583%2581%25E3%2583%25BC%25E3%2583%25A0")
        .await;
    assert_eq!(status, StatusCode::OK);
    let (status, _, _) = site.visit("/api/comments?slug=about%252Fteam").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}
