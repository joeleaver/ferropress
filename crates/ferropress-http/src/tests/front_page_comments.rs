//! Comments at `/` on a live site: the static front page names the page it shows, so a comment
//! written there reaches that page even when the front page setting changes before it is sent;
//! `/` with no static front page names none.

use super::live_site::{LiveSite, boot_live};
use super::*;

/// Create a published page through the admin API; returns its id.
async fn create_page(site: &LiveSite, cookie: &str, slug: &str) -> u64 {
    let (code, body) = site
        .admin(
            "POST",
            "/admin/api/pages",
            cookie,
            serde_json::json!({
                "title": format!("Page {slug}"),
                "slug": slug,
                "status": "published",
                "block_tree": paragraph_block_tree_json(),
                "parent": null,
            }),
        )
        .await;
    assert_eq!(code, StatusCode::OK, "create {slug}: {body}");
    body["id"].as_u64().expect("page id")
}

/// Save settings `values` through the admin API.
async fn save_settings(site: &LiveSite, cookie: &str, values: serde_json::Value) {
    let (code, body) = site
        .admin(
            "PUT",
            "/admin/api/settings",
            cookie,
            serde_json::json!({ "values": values }),
        )
        .await;
    assert_eq!(code, StatusCode::OK, "settings: {body}");
}

/// The page id the document's head gives the comments island.
fn comments_page(html: &str) -> Option<u64> {
    let (head, _) = html.split_once("</head>").expect("a head");
    let (_, rest) = head.split_once("<meta name=\"fp-comments-page\" content=\"")?;
    let (id, _) = rest.split_once('"').expect("closed");
    Some(id.parse().expect("an id"))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_comment_from_the_root_goes_to_the_page_the_visitor_was_reading() {
    let tmp = tempfile::tempdir().unwrap();
    let site = boot_live(tmp.path()).await;
    let cookie = site.admin_session("ann").await;
    let welcome = create_page(&site, &cookie, "welcome").await;
    let other = create_page(&site, &cookie, "other").await;

    let (_, _, listing) = site.visit("/").await;
    assert_eq!(comments_page(&listing), None, "a listing has no thread");

    let front = |id: u64| serde_json::json!({ "reading.show_on_front": "page", "reading.page_on_front": id });
    save_settings(&site, &cookie, front(welcome)).await;
    let read = site
        .visit_until("/", "the static front page", |_, html| {
            html.contains("Page welcome</h1>")
        })
        .await;
    assert_eq!(comments_page(&read), Some(welcome));
    let (_, _, own) = site.visit("/other").await;
    assert_eq!(comments_page(&own), None, "a page elsewhere has its path");

    // The front page changes while the visitor is writing.
    save_settings(&site, &cookie, front(other)).await;
    let now = site
        .visit_until("/", "the new front page", |_, html| {
            html.contains("Page other</h1>")
        })
        .await;
    assert_eq!(comments_page(&now), Some(other));

    let request = Request::builder()
        .method("POST")
        .uri("/api/comments")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(
            serde_json::json!({
                "page": comments_page(&read), "author_name": "Grace", "body": "Lovely.",
            })
            .to_string(),
        ))
        .expect("request builds");
    let response = router(site.state.clone()).oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::CREATED);
    for (page, comments) in [(welcome, 1), (other, 0)] {
        let links = site
            .store
            .get_links(&ferropress_core::query::Edge {
                type_name: TypeName::from(ferropress_core::PAGE_TYPE),
                id: ObjectId(page),
                field: "comments".to_owned(),
            })
            .await
            .expect("the page's comments");
        assert_eq!(links.len(), comments, "page {page}");
    }

    // Back to the latest posts: no thread again.
    save_settings(
        &site,
        &cookie,
        serde_json::json!({ "reading.show_on_front": "posts" }),
    )
    .await;
    let posts = site
        .visit_until("/", "the listing again", |_, html| {
            !html.contains("Page other</h1>")
        })
        .await;
    assert_eq!(comments_page(&posts), None);
}
