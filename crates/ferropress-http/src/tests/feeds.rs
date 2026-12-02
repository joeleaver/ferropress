//! Syndication feeds (RSS + Atom) through the real router. Documents are PARSED as XML (a
//! malformed feed fails the parse) and checked for exactly which items they carry, in which
//! order, with which links, and how conditional GET answers.

use ferropress_core::PAGE_TYPE;
use ferropress_render_form::SiteSettings;
use ferropress_serve::SettingsHandle;

use super::live_site::boot_live;
use super::*;

/// One feed response: status, `Content-Type`, `ETag`, body.
struct Feed {
    status: StatusCode,
    content_type: Option<String>,
    etag: Option<String>,
    body: String,
}

/// GET `path` with the given request headers.
async fn get_feed(state: &AppState, path: &str, headers: &[(&str, &str)]) -> Feed {
    let mut builder = Request::builder().uri(path);
    for (name, value) in headers {
        builder = builder.header(*name, *value);
    }
    let request = builder.body(Body::empty()).expect("request builds");
    let response = router(state.clone())
        .oneshot(request)
        .await
        .expect("router is infallible");
    let header_str = |h| {
        response
            .headers()
            .get(h)
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned)
    };
    let status = response.status();
    let content_type = header_str(header::CONTENT_TYPE);
    let etag = header_str(header::ETAG);
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("response body collects");
    Feed {
        status,
        content_type,
        etag,
        body: String::from_utf8(bytes.to_vec()).expect("utf-8 body"),
    }
}

/// The text of `node`'s first child element named `name` (namespace-agnostic).
fn child_text<'a>(node: roxmltree::Node<'a, '_>, name: &str) -> Option<&'a str> {
    node.children()
        .find(|c| c.tag_name().name() == name)
        .and_then(|c| c.text())
}

/// Each RSS `<item>`'s `(title, link)`, in document order.
fn rss_items(xml: &str) -> Vec<(String, String)> {
    let doc = roxmltree::Document::parse(xml).expect("the RSS feed is well-formed XML");
    assert_eq!(doc.root_element().tag_name().name(), "rss");
    doc.descendants()
        .filter(|n| n.has_tag_name("item"))
        .map(|item| {
            (
                child_text(item, "title").expect("item title").to_owned(),
                child_text(item, "link").expect("item link").to_owned(),
            )
        })
        .collect()
}

/// Seed a post with its own title.
async fn seed_titled(store: &Arc<dyn RhypeStore>, slug: &str, title: &str, status: Status) {
    let id = seed_post(store, slug, status).await;
    let mut patch: HashMap<String, Value> = HashMap::new();
    patch.insert("title".to_owned(), Value::String(title.to_owned()));
    store
        .update(&TypeName::from(POST_TYPE), id, patch)
        .await
        .expect("title the post");
}

/// Seed a published Page (pages are not syndicated).
async fn seed_published_page(store: &Arc<dyn RhypeStore>, slug: &str) {
    let mut fields: HashMap<String, Value> = HashMap::new();
    fields.insert("slug".to_owned(), Value::String(slug.to_owned()));
    fields.insert("path".to_owned(), Value::String(slug.to_owned()));
    fields.insert("title".to_owned(), Value::String("A page".to_owned()));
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

/// A store holding two published posts (one titled with XML specials), a draft, a scheduled
/// post and a published page.
async fn seed_mixed(store: &Arc<dyn RhypeStore>) {
    seed_titled(store, "older", "Older post", Status::Published).await;
    seed_titled(store, "draft-one", "Draft post", Status::Draft).await;
    seed_titled(store, "later-one", "Scheduled post", Status::Scheduled).await;
    seed_published_page(store, "about").await;
    seed_titled(store, "newer", "Fish & <Chips>", Status::Published).await;
}

#[tokio::test]
async fn rss_lists_exactly_the_published_posts_newest_first_with_absolute_links() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, state) = boot_state(tmp.path());
    seed_mixed(&store).await;

    let feed = get_feed(&state, "/feed.xml", &[("host", "blog.example")]).await;
    assert_eq!(feed.status, StatusCode::OK);
    assert_eq!(
        feed.content_type.as_deref(),
        Some("application/rss+xml; charset=utf-8"),
    );
    // Parsing proves the `&`/`<` in a title were escaped; the parsed text is the real title.
    assert_eq!(
        rss_items(&feed.body),
        vec![
            (
                "Fish & <Chips>".to_owned(),
                "http://blog.example/newer".to_owned()
            ),
            (
                "Older post".to_owned(),
                "http://blog.example/older".to_owned()
            ),
        ],
        "drafts, scheduled posts and pages are not syndicated"
    );
    let doc = roxmltree::Document::parse(&feed.body).unwrap();
    let item = doc.descendants().find(|n| n.has_tag_name("item")).unwrap();
    assert_eq!(
        child_text(item, "encoded"),
        Some(format!("<p>{PARAGRAPH_TEXT}</p>").as_str()),
        "the item carries the rendered body"
    );
}

#[tokio::test]
async fn atom_lists_the_same_entries_with_absolute_links() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, state) = boot_state(tmp.path());
    seed_mixed(&store).await;

    let feed = get_feed(&state, "/feed.atom", &[("host", "blog.example")]).await;
    assert_eq!(feed.status, StatusCode::OK);
    assert_eq!(
        feed.content_type.as_deref(),
        Some("application/atom+xml; charset=utf-8"),
    );
    let doc = roxmltree::Document::parse(&feed.body).expect("the Atom feed is well-formed XML");
    assert_eq!(doc.root_element().tag_name().name(), "feed");
    let entries: Vec<(String, String)> = doc
        .descendants()
        .filter(|n| n.tag_name().name() == "entry")
        .map(|entry| {
            let href = entry
                .children()
                .find(|c| c.tag_name().name() == "link")
                .and_then(|l| l.attribute("href"))
                .expect("entry link");
            (
                child_text(entry, "title").expect("entry title").to_owned(),
                href.to_owned(),
            )
        })
        .collect();
    assert_eq!(
        entries,
        vec![
            (
                "Fish & <Chips>".to_owned(),
                "http://blog.example/newer".to_owned()
            ),
            (
                "Older post".to_owned(),
                "http://blog.example/older".to_owned()
            ),
        ]
    );
}

/// Item links are absolute against, in order of preference: the configured `site.url`; the
/// proxy's `X-Forwarded-Proto`/`X-Forwarded-Host`; the `Host` header over plain http. With
/// none of them a link stays root-relative.
#[tokio::test]
async fn item_links_take_their_origin_from_site_url_then_forwarded_headers_then_host() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, state) = boot_state(tmp.path());
    seed_titled(&store, "post", "A post", Status::Published).await;
    let link = |feed: &Feed| rss_items(&feed.body)[0].1.clone();

    let forwarded = [
        ("x-forwarded-proto", "https"),
        ("x-forwarded-host", "public.example"),
        ("host", "internal:8080"),
    ];
    let feed = get_feed(&state, "/feed.xml", &forwarded).await;
    assert_eq!(link(&feed), "https://public.example/post");

    let feed = get_feed(&state, "/feed.xml", &[("host", "internal:8080")]).await;
    assert_eq!(link(&feed), "http://internal:8080/post");

    // An empty forwarded scheme is no scheme: plain http.
    let empty_proto = [("x-forwarded-proto", ""), ("host", "internal:8080")];
    let feed = get_feed(&state, "/feed.xml", &empty_proto).await;
    assert_eq!(link(&feed), "http://internal:8080/post");

    let feed = get_feed(&state, "/feed.xml", &[]).await;
    assert_eq!(link(&feed), "/post", "no origin at all: a relative link");

    let state = state.with_settings(SettingsHandle::new(SiteSettings {
        url: "https://canonical.example/".to_owned(),
        ..SiteSettings::default()
    }));
    let feed = get_feed(&state, "/feed.xml", &forwarded).await;
    assert_eq!(
        link(&feed),
        "https://canonical.example/post",
        "a configured site URL wins over request headers"
    );
}

#[tokio::test]
async fn conditional_get_answers_304_only_for_a_matching_validator() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, state) = boot_state(tmp.path());
    seed_post(&store, PUBLISHED_SLUG, Status::Published).await;

    let first = get_feed(&state, "/feed.xml", &[]).await;
    assert_eq!(first.status, StatusCode::OK);
    let etag = first.etag.expect("the feed carries an ETag");
    assert!(
        etag.len() == 18 && etag.starts_with('"') && etag.ends_with('"'),
        "a strong, quoted 64-bit tag: {etag}"
    );

    let matching = [
        etag.clone(),
        format!("W/{etag}"),
        format!("\"other\", {etag}"),
        "*".to_owned(),
    ];
    for validator in matching {
        let feed = get_feed(&state, "/feed.xml", &[("if-none-match", &validator)]).await;
        assert_eq!(feed.status, StatusCode::NOT_MODIFIED, "{validator}");
        assert!(feed.body.is_empty(), "a 304 carries no body");
        assert_eq!(feed.etag.as_ref(), Some(&etag), "a 304 echoes the ETag");
    }

    for validator in ["\"0000000000000000\"", "W/\"other\"", ""] {
        let feed = get_feed(&state, "/feed.xml", &[("if-none-match", validator)]).await;
        assert_eq!(feed.status, StatusCode::OK, "{validator:?}");
        assert_eq!(feed.body, first.body, "{validator:?} gets the full feed");
    }
}

/// Publishing a post changes the feed and therefore its ETag, so a reader revalidating with
/// the old validator gets the new feed rather than a 304 that hides the new post.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn publishing_a_post_changes_the_etag() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let site = boot_live(tmp.path()).await;
    seed_titled(&site.store, "first", "First", Status::Published).await;
    let before = site
        .visit_until("/feed.xml", "the first post", |_, xml| {
            rss_items(xml).len() == 1
        })
        .await;
    let old_etag = get_feed(&site.state, "/feed.xml", &[])
        .await
        .etag
        .expect("etag");

    seed_titled(&site.store, "second", "Second", Status::Published).await;
    let after = site
        .visit_until("/feed.xml", "the second post", |_, xml| {
            rss_items(xml).len() == 2
        })
        .await;
    assert_ne!(before, after);

    let feed = get_feed(&site.state, "/feed.xml", &[("if-none-match", &old_etag)]).await;
    assert_eq!(
        feed.status,
        StatusCode::OK,
        "the old validator no longer matches"
    );
    assert_eq!(rss_items(&feed.body)[0].0, "Second");
    let new_etag = feed.etag.expect("etag");
    assert_ne!(new_etag, old_etag);
    let feed = get_feed(&site.state, "/feed.xml", &[("if-none-match", &new_etag)]).await;
    assert_eq!(feed.status, StatusCode::NOT_MODIFIED);
}
