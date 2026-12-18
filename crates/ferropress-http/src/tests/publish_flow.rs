//! The blog's core loop, end to end on a live site: an editor publishes, edits, renames and
//! unpublishes a post through the admin API, and each step shows on the public permalink, the
//! front page and the feed, as a visitor would see it.

use super::live_site::{LiveSite, boot_live, listed_posts};
use super::*;

/// A one-paragraph block tree holding `text`.
fn paragraph(text: &str) -> serde_json::Value {
    BlockTree::from_blocks(vec![Block {
        uid: "01J0000000000000000000FLOW".to_owned(),
        kind: BlockKind::Paragraph {
            runs: vec![InlineRun {
                text: text.to_owned(),
                marks: Vec::new(),
                href: None,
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

/// The post body JSON the admin API takes on create and save.
fn post_body(title: &str, slug: &str, status: &str, text: &str) -> serde_json::Value {
    serde_json::json!({
        "title": title,
        "slug": slug,
        "status": status,
        "block_tree": paragraph(text),
    })
}

/// The rendered heading of a single post's page.
fn heading(title: &str) -> String {
    format!("<h1 class=\"article__title\">{title}</h1>")
}

/// The item titles of an RSS document, in document order (parsed, not substring-matched).
fn rss_titles(xml: &str) -> Vec<String> {
    let doc = roxmltree::Document::parse(xml).expect("the feed is well-formed XML");
    doc.descendants()
        .filter(|n| n.has_tag_name("item"))
        .map(|item| {
            item.children()
                .find(|c| c.has_tag_name("title"))
                .and_then(|t| t.text())
                .expect("every item has a title")
                .to_owned()
        })
        .collect()
}

/// Wait until the RSS feed lists exactly `titles`, in that order.
async fn feed_lists(site: &LiveSite, titles: &[&str]) {
    site.visit_until("/feed.xml", &format!("feed items {titles:?}"), |s, xml| {
        s == StatusCode::OK && rss_titles(xml) == titles
    })
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_post_published_in_the_admin_is_served_edited_moved_and_unpublished() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let site = boot_live(tmp.path()).await;
    let cookie = site.admin_session("editor").await;

    // Publish. The permalink serves the post's title and body inside the page chrome.
    let (status, created) = site
        .admin(
            "POST",
            "/admin/api/posts",
            &cookie,
            post_body(
                "First light",
                "first-light",
                "published",
                "Dawn over the moor.",
            ),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{created}");
    let first = created["id"].as_u64().expect("created id");
    let page = site
        .visit_until("/first-light", "the published post", |s, b| {
            s == StatusCode::OK && b.contains("Dawn over the moor.")
        })
        .await;
    assert!(page.contains(&heading("First light")), "{page}");
    assert!(page.contains("<p>Dawn over the moor.</p>"), "{page}");
    assert!(page.starts_with("<!doctype html>"), "{page}");

    // Edit the body. The permalink serves the new text and never again the old one.
    let (status, saved) = site
        .admin(
            "PUT",
            &format!("/admin/api/posts/{first}"),
            &cookie,
            post_body("First light", "first-light", "published", "Rain by noon."),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    let page = site
        .visit_until("/first-light", "the edited body", |s, b| {
            s == StatusCode::OK && b.contains("Rain by noon.")
        })
        .await;
    assert!(!page.contains("Dawn over the moor."), "stale body: {page}");
    // A second read (a cache hit now) is the same edited page.
    let (status, _, again) = site.visit("/first-light").await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        again.contains("Rain by noon.") && !again.contains("Dawn"),
        "{again}"
    );

    // A second post: newest first on the front page and in the feed.
    let (status, created) = site
        .admin(
            "POST",
            "/admin/api/posts",
            &cookie,
            post_body("Second light", "second-light", "published", "Dusk."),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{created}");
    let front = site
        .visit_until("/", "both posts listed", |s, b| {
            s == StatusCode::OK && listed_posts(b).len() == 2
        })
        .await;
    assert_eq!(
        listed_posts(&front),
        vec![
            ("/second-light".to_owned(), "Second light".to_owned()),
            ("/first-light".to_owned(), "First light".to_owned()),
        ]
    );
    feed_lists(&site, &["Second light", "First light"]).await;

    // Rename the slug: the old URL 301s to the new one, which serves the post, and the
    // front page links the new URL.
    let (status, saved) = site
        .admin(
            "PUT",
            &format!("/admin/api/posts/{first}"),
            &cookie,
            post_body(
                "First light",
                "first-light-again",
                "published",
                "Rain by noon.",
            ),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    let page = site
        .visit_until("/first-light-again", "the post at its new URL", |s, _| {
            s == StatusCode::OK
        })
        .await;
    assert!(
        page.contains(&heading("First light")) && page.contains("Rain by noon."),
        "{page}"
    );
    // The redirect reaches the live table off the change feed, like the page itself.
    site.visit_until("/first-light", "a 301 from the old URL", |s, _| {
        s == StatusCode::MOVED_PERMANENTLY
    })
    .await;
    let (status, location, _) = site.visit("/first-light").await;
    assert_eq!(status, StatusCode::MOVED_PERMANENTLY);
    assert_eq!(location.as_deref(), Some("/first-light-again"));
    let front = site
        .visit_until("/", "the renamed link", |_, b| {
            listed_posts(b)
                .iter()
                .any(|(href, _)| href == "/first-light-again")
        })
        .await;
    assert_eq!(
        listed_posts(&front)[1],
        ("/first-light-again".to_owned(), "First light".to_owned())
    );

    // Unpublish: the permalink 404s, and the post leaves the front page and the feed.
    let (status, saved) = site
        .admin(
            "PUT",
            &format!("/admin/api/posts/{first}"),
            &cookie,
            post_body("First light", "first-light-again", "draft", "Rain by noon."),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    let gone = site
        .visit_until("/first-light-again", "a 404", |s, _| {
            s == StatusCode::NOT_FOUND
        })
        .await;
    assert!(
        gone.contains(ferropress_serve::NOT_FOUND_TITLE) && !gone.contains("Rain by noon."),
        "{gone}"
    );
    let front = site
        .visit_until("/", "only the second post", |_, b| {
            listed_posts(b).len() == 1
        })
        .await;
    assert_eq!(
        listed_posts(&front),
        vec![("/second-light".to_owned(), "Second light".to_owned())]
    );
    feed_lists(&site, &["Second light"]).await;
}
