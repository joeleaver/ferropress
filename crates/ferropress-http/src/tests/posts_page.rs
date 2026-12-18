//! The posts page (`reading.page_for_posts`) on a live site, as a visitor sees it: beside a
//! static homepage the post listing and its pagination live at the posts page's path, the
//! root's old `/page/{n}` URLs and the listing's `/page/1` 301 to their canonical addresses,
//! and a renamed posts page takes its listing along, the old listing URLs redirecting like
//! WordPress's. The redirects table can't shadow the listing.

use super::live_site::{LiveSite, boot_live, listed_posts};
use super::*;

/// A one-paragraph block tree holding `text`.
fn paragraph(text: &str) -> serde_json::Value {
    BlockTree::from_blocks(vec![Block {
        uid: "01J0000000000000000000BLOG".to_owned(),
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

/// A page's save body (create and update).
fn page_body(title: &str, slug: &str, text: &str) -> serde_json::Value {
    serde_json::json!({
        "title": title,
        "slug": slug,
        "status": "published",
        "block_tree": paragraph(text),
        "parent": null,
    })
}

/// Create a published page through the admin API; returns its id.
async fn create_page(site: &LiveSite, cookie: &str, title: &str, slug: &str, text: &str) -> u64 {
    let (code, body) = site
        .admin(
            "POST",
            "/admin/api/pages",
            cookie,
            page_body(title, slug, text),
        )
        .await;
    assert_eq!(code, StatusCode::OK, "create page {slug}: {body}");
    body["id"].as_u64().expect("page id")
}

/// The titles a listing shows, in order.
fn titles(body: &str) -> Vec<String> {
    listed_posts(body).into_iter().map(|(_, t)| t).collect()
}

/// A live site with a static homepage ("Welcome"), a posts page "blog" and three posts,
/// one per listing page. Returns the site, the admin cookie and the posts page's id.
async fn site_with_a_blog(dir: &Path) -> (LiveSite, String, u64) {
    let site = boot_live(dir).await;
    let cookie = site.admin_session("ann").await;
    let home = create_page(&site, &cookie, "Welcome", "welcome", "The front door.").await;
    let blog = create_page(&site, &cookie, "Blog", "blog", "Never shown.").await;
    for (title, slug) in [("One", "one"), ("Two", "two"), ("Three", "three")] {
        let (code, body) = site
            .admin(
                "POST",
                "/admin/api/posts",
                &cookie,
                serde_json::json!({
                    "title": title, "slug": slug, "status": "published",
                    "block_tree": paragraph(title),
                }),
            )
            .await;
        assert_eq!(code, StatusCode::OK, "create post {slug}: {body}");
        // Distinct publish instants, so the listing's order is the creation order.
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
    let (code, body) = site
        .admin(
            "PUT",
            "/admin/api/settings",
            &cookie,
            serde_json::json!({ "values": {
                "reading.show_on_front": "page",
                "reading.page_on_front": home,
                "reading.page_for_posts": blog,
                "reading.posts_per_page": 1,
            }}),
        )
        .await;
    assert_eq!(code, StatusCode::OK, "settings: {body}");
    (site, cookie, blog)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_listing_lives_at_the_posts_page_beside_a_static_homepage() {
    let dir = tempfile::tempdir().unwrap();
    let (site, _cookie, _blog) = site_with_a_blog(dir.path()).await;

    let front = site
        .visit_until("/", "the static homepage", |s, b| {
            s == StatusCode::OK && b.contains("The front door.")
        })
        .await;
    assert!(titles(&front).is_empty(), "no listing on the homepage");

    let blog = site
        .visit_until("/blog", "the listing at the posts page", |s, b| {
            s == StatusCode::OK && titles(b) == ["Three"]
        })
        .await;
    assert!(
        !blog.contains("Never shown."),
        "the page itself is not rendered"
    );
    let (code, _, page2) = site.visit("/blog/page/2").await;
    assert_eq!(code, StatusCode::OK);
    assert_eq!(titles(&page2), ["Two"]);
    let (code, _, page3) = site.visit("/blog/page/3/").await;
    assert_eq!(code, StatusCode::OK);
    assert_eq!(titles(&page3), ["One"]);
    let (code, _, _) = site.visit("/blog/page/4").await;
    assert_eq!(code, StatusCode::NOT_FOUND);

    // Canonical addresses: the listing's page 1 has no suffix, and the root's old pages
    // moved to the posts page (WordPress redirects them the same way). Queries are kept.
    let (code, to, _) = site.visit("/blog/page/1?utm=x").await;
    assert_eq!(code, StatusCode::MOVED_PERMANENTLY);
    assert_eq!(to.as_deref(), Some("/blog?utm=x"));
    let (code, to, _) = site.visit("/page/2?utm=x").await;
    assert_eq!(code, StatusCode::MOVED_PERMANENTLY);
    assert_eq!(to.as_deref(), Some("/blog/page/2?utm=x"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_renamed_posts_page_takes_its_listing_and_leaves_redirects() {
    let dir = tempfile::tempdir().unwrap();
    let (site, cookie, blog) = site_with_a_blog(dir.path()).await;
    site.visit_until("/blog/page/2", "the listing's page 2", |s, b| {
        s == StatusCode::OK && titles(b) == ["Two"]
    })
    .await;

    let (code, body) = site
        .admin(
            "PUT",
            &format!("/admin/api/pages/{blog}"),
            &cookie,
            page_body("News", "news", "Never shown."),
        )
        .await;
    assert_eq!(code, StatusCode::OK, "rename: {body}");

    site.visit_until("/news/page/2", "the listing at its new path", |s, b| {
        s == StatusCode::OK && titles(b) == ["Two"]
    })
    .await;
    let news = site
        .visit_until("/news", "page 1 at its new path", |s, b| {
            s == StatusCode::OK && titles(b) == ["Three"]
        })
        .await;
    assert!(
        news.contains("news&#x2f;page&#x2f;2"),
        "the pager follows: {news}"
    );
    let (code, to, _) = site.visit("/blog").await;
    assert_eq!(code, StatusCode::MOVED_PERMANENTLY);
    assert_eq!(to.as_deref(), Some("/news"));
    let (code, to, _) = site.visit("/blog/page/2").await;
    assert_eq!(code, StatusCode::MOVED_PERMANENTLY);
    assert_eq!(to.as_deref(), Some("/news/page/2"));

    // The listing's own paths can't be claimed by a hand-made redirect.
    for from in ["/news", "/news/page/2"] {
        let (code, body) = site
            .admin(
                "POST",
                "/admin/api/redirects",
                &cookie,
                serde_json::json!({ "from_path": from, "to_path": "/elsewhere" }),
            )
            .await;
        assert_eq!(code, StatusCode::CONFLICT, "{from}: {body}");
        assert_eq!(body["field"], "from_path", "{body}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn clearing_the_setting_gives_the_page_back() {
    let dir = tempfile::tempdir().unwrap();
    let (site, cookie, _blog) = site_with_a_blog(dir.path()).await;
    site.visit_until("/blog", "the listing", |s, b| {
        s == StatusCode::OK && titles(b) == ["Three"]
    })
    .await;

    let (code, body) = site
        .admin(
            "PUT",
            "/admin/api/settings",
            &cookie,
            serde_json::json!({ "values": { "reading.page_for_posts": null } }),
        )
        .await;
    assert_eq!(code, StatusCode::OK, "{body}");
    let page = site
        .visit_until("/blog", "the page itself", |s, b| {
            s == StatusCode::OK && b.contains("Never shown.")
        })
        .await;
    assert!(titles(&page).is_empty());
    // With no posts page, a static homepage has no listing pages at all.
    let (code, _, _) = site.visit("/page/2").await;
    assert_eq!(code, StatusCode::NOT_FOUND);
    let (code, _, _) = site.visit("/blog/page/2").await;
    assert_eq!(code, StatusCode::NOT_FOUND);
}

/// "A static page" with no homepage picked: the root falls back to the listing, whose pager
/// points at the posts page, so the root's own `/page/{n}` goes there too.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn without_a_homepage_the_roots_older_pages_still_move_to_the_posts_page() {
    let dir = tempfile::tempdir().unwrap();
    let (site, cookie, _blog) = site_with_a_blog(dir.path()).await;
    let (code, body) = site
        .admin(
            "PUT",
            "/admin/api/settings",
            &cookie,
            serde_json::json!({ "values": { "reading.page_on_front": null } }),
        )
        .await;
    assert_eq!(code, StatusCode::OK, "{body}");
    site.visit_until("/", "the fallback listing", |s, b| {
        s == StatusCode::OK && titles(b) == ["Three"]
    })
    .await;
    let (code, to, _) = site.visit("/page/2").await;
    assert_eq!(code, StatusCode::MOVED_PERMANENTLY);
    assert_eq!(to.as_deref(), Some("/blog/page/2"));
}

/// Only the posts page's own path has a `/page/1` to normalize: a doubled suffix is no
/// listing page, and is not sent to one.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_doubled_page_suffix_is_not_normalized() {
    let dir = tempfile::tempdir().unwrap();
    let (site, _cookie, _blog) = site_with_a_blog(dir.path()).await;
    site.visit_until("/blog", "the listing", |s, b| {
        s == StatusCode::OK && titles(b) == ["Three"]
    })
    .await;
    let (code, to, _) = site.visit("/blog/page/2/page/1").await;
    assert_eq!(to, None);
    assert_eq!(code, StatusCode::NOT_FOUND);
}
