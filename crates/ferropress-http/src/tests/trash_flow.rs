//! The trash on a live site: a published post moved to the trash leaves every public
//! surface (its permalink, the front page, its category archive, the feed and the
//! sitemap), as a visitor would see it, and the post beside it stays.

use super::archives::{seed_taxonomy, seed_term_in};
use super::live_site::{LiveSite, boot_live_over, listed_posts};
use super::*;

/// The text of every element named `tag` in an XML document, in order.
fn xml_texts(xml: &str, tag: &str) -> Vec<String> {
    let doc = roxmltree::Document::parse(xml).expect("well-formed XML");
    doc.descendants()
        .filter(|n| n.tag_name().name() == tag)
        .filter_map(|n| n.text())
        .map(str::to_owned)
        .collect()
}

/// Publish a post titled `title` at `/slug` in category `term` through the admin API.
async fn publish(site: &LiveSite, cookie: &str, title: &str, slug: &str, term: ObjectId) -> u64 {
    let (status, body) = site
        .admin(
            "POST",
            "/admin/api/posts",
            cookie,
            serde_json::json!({
                "title": title,
                "slug": slug,
                "status": "published",
                "block_tree": paragraph_block_tree_json(),
                "terms": [term.0],
            }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body["id"].as_u64().expect("id")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_trashed_post_leaves_its_permalink_the_listings_the_feed_and_the_sitemap() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let store: Arc<dyn RhypeStore> =
        Arc::new(EmbeddedStore::open_in_memory().expect("open in-memory store"));
    let category = seed_taxonomy(&store, "category", true).await;
    let news = seed_term_in(&store, category, "news", "News").await;
    let site = boot_live_over(tmp.path(), store).await;
    let cookie = site.admin_session("editor").await;

    publish(&site, &cookie, "Staying", "staying", news).await;
    let leaving = publish(&site, &cookie, "Leaving", "leaving", news).await;
    let both = vec![
        ("/leaving".to_owned(), "Leaving".to_owned()),
        ("/staying".to_owned(), "Staying".to_owned()),
    ];
    site.visit_until("/leaving", "the published post", |s, _| s == StatusCode::OK)
        .await;
    for listing in ["/", "/category/news"] {
        site.visit_until(listing, "both posts listed", |_, b| listed_posts(b) == both)
            .await;
    }
    site.visit_until("/feed.xml", "both posts in the feed", |_, xml| {
        xml_texts(xml, "title").iter().any(|t| t == "Leaving")
    })
    .await;
    site.visit_until("/sitemap.xml", "both posts in the sitemap", |_, xml| {
        xml_texts(xml, "loc")
            .iter()
            .any(|l| l.ends_with("/leaving"))
    })
    .await;

    let (status, body) = site
        .admin(
            "POST",
            &format!("/admin/api/posts/{leaving}/trash"),
            &cookie,
            serde_json::json!({}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");

    site.visit_until("/leaving", "a 404", |s, _| s == StatusCode::NOT_FOUND)
        .await;
    let only = vec![("/staying".to_owned(), "Staying".to_owned())];
    for listing in ["/", "/category/news"] {
        site.visit_until(listing, "only the staying post", |_, b| {
            listed_posts(b) == only
        })
        .await;
    }
    let feed = site
        .visit_until("/feed.xml", "the feed without it", |_, xml| {
            !xml_texts(xml, "title").iter().any(|t| t == "Leaving")
        })
        .await;
    assert!(
        xml_texts(&feed, "title").iter().any(|t| t == "Staying"),
        "{feed}"
    );
    let sitemap = site
        .visit_until("/sitemap.xml", "the sitemap without it", |_, xml| {
            !xml_texts(xml, "loc")
                .iter()
                .any(|l| l.ends_with("/leaving"))
        })
        .await;
    assert!(
        xml_texts(&sitemap, "loc")
            .iter()
            .any(|l| l.ends_with("/staying")),
        "{sitemap}"
    );
}
