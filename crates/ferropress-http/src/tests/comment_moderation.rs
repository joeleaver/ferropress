//! Comment moderation end to end on a live site: a visitor's comment is held, a moderator
//! approves it in the admin, and it appears on the post (the island's live thread and the
//! regen-rebuilt Recent Comments widget); unapproving takes it off both again.
//!
//! Waits are event-driven: each admin write's commit is read off a change-feed subscription
//! opened before the write, and the test awaits the regen loop applying exactly that commit
//! ([`PrerenderCache::applied`](ferropress_serve::PrerenderCache::applied)) before reading.

use futures_core::stream::BoxStream;
use tokio_stream::StreamExt;

use ferropress_core::query::{FeedEvent, SubscribeFilter};
use ferropress_core::{COMMENT_TYPE, Status, WIDGET_TYPE};

use super::live_site::{LiveSite, boot_live_over};
use super::*;

/// Open a change subscription for `type_name` (optionally one object) BEFORE a write.
async fn watch(
    site: &LiveSite,
    type_name: &str,
    object: Option<ObjectId>,
) -> BoxStream<'static, FeedEvent> {
    site.store
        .subscribe(SubscribeFilter {
            type_name: Some(TypeName::from(type_name)),
            object_id: object,
            ..SubscribeFilter::default()
        })
        .await
        .expect("subscribe")
}

/// Take the next change off `feed` and wait until the regen loop has applied it.
async fn settle(site: &LiveSite, feed: &mut BoxStream<'static, FeedEvent>) {
    let version = match feed.next().await.expect("the write reaches the feed") {
        FeedEvent::Change(change) => change.version,
        FeedEvent::Resync { reason } => panic!("unexpected feed gap: {reason}"),
    };
    site.state.cache.applied(version).await;
}

/// One anonymous JSON POST → (status, JSON body).
async fn public_post(
    site: &LiveSite,
    uri: &str,
    body: serde_json::Value,
) -> (StatusCode, serde_json::Value) {
    let request = Request::builder()
        .method("POST")
        .uri(uri)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(body.to_string()))
        .expect("request builds");
    let response = router(site.state.clone())
        .oneshot(request)
        .await
        .expect("infallible");
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("body");
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null),
    )
}

/// The author names in the island's public thread for `slug`.
async fn thread(site: &LiveSite, slug: &str) -> Vec<String> {
    let (status, _, body) = site.visit(&format!("/api/comments?slug={slug}")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    serde_json::from_str::<serde_json::Value>(&body)
        .expect("json")
        .as_array()
        .expect("list")
        .iter()
        .map(|c| c["author_name"].as_str().expect("name").to_owned())
        .collect()
}

/// The post page's Recent Comments widget lists `who` (the widget's author span).
async fn widget_lists(site: &LiveSite, who: &str) -> bool {
    let (status, _, body) = site.visit("/hello").await;
    assert_eq!(status, StatusCode::OK);
    body.contains(&format!(
        r#"<span class="fp-widget-comment__author">{who}</span>"#
    ))
}

#[tokio::test]
async fn an_approved_comment_appears_on_the_post_and_an_unapproved_one_leaves_it() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let store: Arc<dyn RhypeStore> =
        Arc::new(EmbeddedStore::open_in_memory().expect("open in-memory store"));
    seed_post(&store, "hello", Status::Published).await;
    let site = boot_live_over(tmp.path(), store).await;
    let cookie = site.admin_session("moderator").await;

    // A Recent Comments widget in the sidebar, applied before anything is read.
    let mut widgets = watch(&site, WIDGET_TYPE, None).await;
    let (status, widget) = site
        .admin(
            "POST",
            "/admin/api/widgets",
            &cookie,
            serde_json::json!({ "area": "sidebar", "kind": "recent_comments" }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{widget}");
    settle(&site, &mut widgets).await;

    // A visitor comments: held for moderation, so neither surface shows it.
    let (status, created) = public_post(
        &site,
        "/api/comments",
        serde_json::json!({ "slug": "hello", "author_name": "Grace", "body": "Lovely post." }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let id = ObjectId(created["id"].as_u64().expect("comment id"));
    assert!(thread(&site, "hello").await.is_empty());
    assert!(!widget_lists(&site, "Grace").await);

    // The moderator finds it in the pending queue, with its post.
    let (status, pending) = site
        .admin(
            "GET",
            "/admin/api/comments?status=pending",
            &cookie,
            serde_json::Value::Null,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{pending}");
    assert_eq!(pending["counts"]["pending"], 1);
    assert_eq!(pending["comments"][0]["id"], id.0);
    assert_eq!(pending["comments"][0]["on"]["url"], "/hello");

    // Approve: the island thread shows it at once, the widget once regen applies it.
    let mut comment = watch(&site, COMMENT_TYPE, Some(id)).await;
    let approve = format!("/admin/api/comments/{}/approve", id.0);
    let (status, row) = site
        .admin("POST", &approve, &cookie, serde_json::Value::Null)
        .await;
    assert_eq!(
        (status, row["status"].as_str()),
        (StatusCode::OK, Some("approved")),
        "{row}"
    );
    assert_eq!(thread(&site, "hello").await, ["Grace"]);
    settle(&site, &mut comment).await;
    assert!(
        widget_lists(&site, "Grace").await,
        "the widget lists the approved comment"
    );

    // Unapprove: gone from both.
    let unapprove = format!("/admin/api/comments/{}/unapprove", id.0);
    let (status, _) = site
        .admin("POST", &unapprove, &cookie, serde_json::Value::Null)
        .await;
    assert_eq!(status, StatusCode::OK);
    assert!(thread(&site, "hello").await.is_empty());
    settle(&site, &mut comment).await;
    assert!(
        !widget_lists(&site, "Grace").await,
        "the widget drops the unapproved comment"
    );
}
