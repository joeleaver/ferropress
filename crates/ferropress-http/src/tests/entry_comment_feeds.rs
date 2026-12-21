//! Each post's and page's own comments feed on a live site, as a feed reader sees it:
//! `<permalink>/feed` and `…/feed/atom` list the entry's approved comments and follow
//! moderation, an unpublished entry's is a 404, a moved entry's old feed address forwards,
//! and the page advertises its feed.

use ferropress_core::{COMMENT_TYPE, PAGE_TYPE, REDIRECT_TYPE};

use super::live_site::{LiveSite, boot_live_over};
use super::redirects::seed_redirect;
use super::*;

/// A published page at `path`.
async fn seed_page_at(store: &Arc<dyn RhypeStore>, path: &str, status: Status) -> ObjectId {
    let slug = path.rsplit('/').next().unwrap_or(path);
    let mut fields: HashMap<String, Value> = HashMap::new();
    fields.insert("slug".to_owned(), Value::String(slug.to_owned()));
    fields.insert("path".to_owned(), Value::String(path.to_owned()));
    fields.insert("title".to_owned(), Value::String(format!("Page {path}")));
    fields.insert(
        "status".to_owned(),
        Value::String(status.as_str().to_owned()),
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

/// An approved comment by `name` on the entry `field` (`post` or `page`) names.
async fn seed_approved(store: &Arc<dyn RhypeStore>, field: &str, on: ObjectId, name: &str) {
    let mut c: HashMap<String, Value> = HashMap::new();
    c.insert("status".to_owned(), Value::String("approved".to_owned()));
    c.insert("body".to_owned(), Value::String(format!("From {name}.")));
    c.insert("author_name".to_owned(), Value::String(name.to_owned()));
    c.insert("created_at".to_owned(), Value::DateTime(1_767_225_600_000));
    c.insert("meta".to_owned(), Value::Json(serde_json::json!({})));
    c.insert(field.to_owned(), Value::U64(on.0));
    store
        .create(&TypeName::from(COMMENT_TYPE), c)
        .await
        .expect("seed comment");
}

fn in_memory() -> Arc<dyn RhypeStore> {
    Arc::new(EmbeddedStore::open_in_memory().expect("open in-memory store"))
}

/// One anonymous GET → (status, `Content-Type`).
async fn content_type(site: &LiveSite, path: &str) -> (StatusCode, Option<String>) {
    let request = Request::builder()
        .uri(path)
        .body(Body::empty())
        .expect("request builds");
    let response = router(site.state.clone())
        .oneshot(request)
        .await
        .expect("infallible");
    let kind = response
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    (response.status(), kind)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_posts_feed_follows_moderation() {
    let tmp = tempfile::tempdir().unwrap();
    let store = in_memory();
    seed_post(&store, "hello", Status::Published).await;
    let site = boot_live_over(tmp.path(), store).await;
    let cookie = site.admin_session("moderator").await;

    assert_eq!(
        content_type(&site, "/hello/feed/").await,
        (
            StatusCode::OK,
            Some("application/rss+xml; charset=utf-8".to_owned())
        )
    );
    assert_eq!(
        content_type(&site, "/hello/feed/atom").await,
        (
            StatusCode::OK,
            Some("application/atom+xml; charset=utf-8".to_owned())
        )
    );

    let request = Request::builder()
        .method("POST")
        .uri("/api/comments")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(
            serde_json::json!({ "slug": "hello", "author_name": "Grace", "body": "Lovely." })
                .to_string(),
        ))
        .expect("request builds");
    let response = router(site.state.clone()).oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::CREATED);
    let created: serde_json::Value = serde_json::from_slice(
        &axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap(),
    )
    .unwrap();
    let id = created["id"].as_u64().expect("comment id");

    let (status, _, held) = site.visit("/hello/feed").await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        !held.contains("Grace"),
        "a held comment is not syndicated: {held}"
    );

    let approve = format!("/admin/api/comments/{id}/approve");
    let (status, _) = site
        .admin("POST", &approve, &cookie, serde_json::Value::Null)
        .await;
    assert_eq!(status, StatusCode::OK);
    let approved = site
        .visit_until("/hello/feed", "the approved comment", |s, body| {
            s == StatusCode::OK && body.contains("By: Grace")
        })
        .await;
    assert!(approved.contains("Lovely."), "{approved}");

    let unapprove = format!("/admin/api/comments/{id}/unapprove");
    let (status, _) = site
        .admin("POST", &unapprove, &cookie, serde_json::Value::Null)
        .await;
    assert_eq!(status, StatusCode::OK);
    site.visit_until("/hello/feed", "the comment gone again", |s, body| {
        s == StatusCode::OK && !body.contains("Grace")
    })
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn only_a_published_entry_has_a_feed_and_a_page_at_the_path_keeps_it() {
    let tmp = tempfile::tempdir().unwrap();
    let store = in_memory();
    for (slug, status) in [
        ("draft", Status::Draft),
        ("private", Status::Private),
        ("scheduled", Status::Scheduled),
        ("trashed", Status::Trashed),
    ] {
        seed_post(&store, slug, status).await;
    }
    let about = seed_page_at(&store, "about", Status::Published).await;
    seed_approved(&store, "page", about, "Visitor").await;
    seed_page_at(&store, "docs", Status::Published).await;
    seed_page_at(&store, "docs/feed", Status::Published).await;
    let site = boot_live_over(tmp.path(), store).await;

    for path in [
        "/draft/feed",
        "/private/feed",
        "/scheduled/feed/atom",
        "/trashed/feed",
        "/nothing/feed",
    ] {
        let (status, _, _) = site.visit(path).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{path}");
    }
    let (status, _, body) = site.visit("/about/feed").await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("Comments on: Page about") && body.contains("By: Visitor"));

    let (status, _, body) = site.visit("/docs/feed").await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        body.contains("<!doctype html>"),
        "the child page slugged `feed` keeps its address: {body}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_posts_page_has_no_comments_feed() {
    let tmp = tempfile::tempdir().unwrap();
    let store = in_memory();
    let blog = seed_page_at(&store, "blog", Status::Published).await;
    let site = boot_live_over(tmp.path(), store).await;
    let cookie = site.admin_session("admin").await;
    let (code, body) = site
        .admin(
            "PUT",
            "/admin/api/settings",
            &cookie,
            serde_json::json!({ "values": {
                "reading.show_on_front": "page",
                "reading.page_for_posts": blog.0,
            } }),
        )
        .await;
    assert_eq!(code, StatusCode::OK, "{body}");
    site.visit_until("/blog/feed", "the posts page's feed gone", |s, _| {
        s == StatusCode::NOT_FOUND
    })
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_old_permalinks_feed_forwards_and_a_stale_redirect_never_hides_a_live_feed() {
    let tmp = tempfile::tempdir().unwrap();
    let store = in_memory();
    seed_post(&store, "hello-world", Status::Published).await;
    seed_post(&store, "unfinished", Status::Draft).await;
    seed_redirect(&store, "/2023/11/06/hello-world", "/hello-world").await;
    seed_redirect(&store, "/2023/11/07/unfinished", "/unfinished").await;
    seed_redirect(&store, "/hello-world/feed", "/comments/feed").await;
    let site = boot_live_over(tmp.path(), store).await;

    for (from, to) in [
        ("/2023/11/06/hello-world/feed/", "/hello-world/feed"),
        (
            "/2023/11/06/hello-world/feed/atom/",
            "/hello-world/feed/atom",
        ),
    ] {
        let (status, location, _) = site.visit(from).await;
        assert_eq!(
            (status, location.as_deref()),
            (StatusCode::MOVED_PERMANENTLY, Some(to)),
            "{from}"
        );
    }
    let (status, _, _) = site.visit("/2023/11/07/unfinished/feed").await;
    assert_eq!(
        status,
        StatusCode::NOT_FOUND,
        "a redirect to a draft carries no feed"
    );

    let (status, location, body) = site.visit("/hello-world/feed").await;
    assert_eq!((status, location), (StatusCode::OK, None));
    assert!(body.contains("Comments on: Hello World"), "{body}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_redirect_from_an_entrys_feed_is_refused() {
    let tmp = tempfile::tempdir().unwrap();
    let store = in_memory();
    seed_post(&store, "hello", Status::Draft).await;
    let site = boot_live_over(tmp.path(), store).await;
    let cookie = site.admin_session("admin").await;
    let (status, body) = site
        .admin(
            "POST",
            "/admin/api/redirects",
            &cookie,
            serde_json::json!({ "from_path": "/hello/feed", "to_path": "/elsewhere" }),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert!(body.to_string().contains("comments feed"), "{body}");
    assert!(
        site.store
            .scan(&TypeName::from(REDIRECT_TYPE))
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_page_advertises_its_feed_while_it_takes_comments_or_has_some() {
    let tmp = tempfile::tempdir().unwrap();
    let store = in_memory();
    seed_post(&store, "open", Status::Published).await;
    let closed = seed_post(&store, "closed", Status::Published).await;
    let discussed = seed_post(&store, "discussed", Status::Published).await;
    for id in [closed, discussed] {
        let mut patch: HashMap<String, Value> = HashMap::new();
        patch.insert("comments_open".to_owned(), Value::Bool(false));
        store
            .update(&TypeName::from(POST_TYPE), id, patch)
            .await
            .unwrap();
    }
    seed_approved(&store, "post", discussed, "Ada").await;
    let site = boot_live_over(tmp.path(), store).await;

    let link = |slug: &str| {
        format!(
            r#"<link rel="alternate" type="application/rss+xml" title="Hello World — Comments feed" href="&#x2f;{slug}&#x2f;feed">"#
        )
    };
    for (slug, advertised) in [("open", true), ("closed", false), ("discussed", true)] {
        let (status, _, body) = site.visit(&format!("/{slug}")).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body.contains(&link(slug)), advertised, "/{slug}: {body}");
    }
    let (status, _, body) = site.visit("/closed/feed").await;
    assert_eq!(status, StatusCode::OK, "closed comments keep the feed");
    assert!(!body.contains("<item>"), "{body}");
    let (_, _, body) = site.visit("/discussed/feed").await;
    assert!(body.contains("By: Ada"), "{body}");
}
