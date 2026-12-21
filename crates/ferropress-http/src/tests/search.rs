//! Keyword search on a live site, as a visitor and an agent use it: the results page at
//! `/?s=`, `/api/search` on a store without semantic search (the embedded one), and MCP's
//! `search_content`, each kept current by the regen loop as posts are published and
//! unpublished through the admin API. Nothing unpublished is ever found.

use axum::http::HeaderMap;
use serde_json::json;

use super::archives::{seed_taxonomy, seed_term_in};
use super::live_site::{LiveSite, boot_live, boot_live_over, unescape_html};
use super::*;
use crate::mcp::tests::{call, ok, token_for};

/// The post body JSON the admin API takes on create and save: one paragraph of `text`.
fn post_body(title: &str, slug: &str, status: &str, text: &str) -> serde_json::Value {
    let tree = BlockTree::from_blocks(vec![Block {
        uid: "01J0000000000000000000SRCH".to_owned(),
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
    }]);
    json!({
        "title": title,
        "slug": slug,
        "status": status,
        "block_tree": tree.to_json_value().expect("block tree serializes"),
    })
}

/// Create a post through the admin API; returns its id.
async fn create(site: &LiveSite, cookie: &str, body: serde_json::Value) -> u64 {
    let (status, created) = site.admin("POST", "/admin/api/posts", cookie, body).await;
    assert_eq!(status, StatusCode::OK, "{created}");
    created["id"].as_u64().expect("created id")
}

/// GET `path`; returns (status, headers, body).
async fn fetch(site: &LiveSite, path: &str) -> (StatusCode, HeaderMap, String) {
    let request = Request::builder()
        .uri(path)
        .body(Body::empty())
        .expect("request builds");
    let response = router(site.state.clone())
        .oneshot(request)
        .await
        .expect("router is infallible");
    let status = response.status();
    let headers = response.headers().clone();
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("response body collects");
    (
        status,
        headers,
        String::from_utf8(bytes.to_vec()).expect("utf-8 body"),
    )
}

/// The result links (`href`s) of a results page, in order.
fn result_links(html: &str) -> Vec<String> {
    let doc = scraper::Html::parse_document(html);
    let links = scraper::Selector::parse("ol.search-results a.search-results__title")
        .expect("a valid selector");
    doc.select(&links)
        .filter_map(|a| a.value().attr("href").map(str::to_owned))
        .collect()
}

/// Wait until `/?s=<words>` lists exactly `links`, in order.
async fn results_are(site: &LiveSite, words: &str, links: &[&str]) -> String {
    let path = format!("/?s={words}");
    site.visit_until(&path, &format!("results {links:?}"), |status, html| {
        status == StatusCode::OK && result_links(html) == links
    })
    .await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_results_page_finds_published_posts_by_title_and_text_and_nothing_else() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let site = boot_live(tmp.path()).await;
    let cookie = site.admin_session("editor").await;
    create(
        &site,
        &cookie,
        post_body(
            "Compost basics",
            "compost-basics",
            "published",
            "Worms do the work.",
        ),
    )
    .await;
    let notes = create(
        &site,
        &cookie,
        post_body(
            "Garden notes",
            "garden-notes",
            "published",
            "Turn the compost weekly.",
        ),
    )
    .await;
    create(
        &site,
        &cookie,
        post_body(
            "Compost secret",
            "compost-secret",
            "draft",
            "Worms and more worms.",
        ),
    )
    .await;

    // A title match ranks above a body match; the draft is never found.
    let html = results_are(&site, "compost", &["/compost-basics", "/garden-notes"]).await;
    assert!(
        html.contains("Search results for"),
        "the built-in theme heads the page; was:\n{html}"
    );
    assert!(!html.contains("Compost secret"), "{html}");
    // A body word.
    results_are(&site, "worms", &["/compost-basics"]).await;
    // Every word must match; case and accents don't matter; a word matches the words it begins.
    results_are(&site, "WORMS+compost", &["/compost-basics"]).await;
    results_are(&site, "gard%C3%A9n", &["/garden-notes"]).await;
    results_are(&site, "comp", &["/compost-basics", "/garden-notes"]).await;

    // The page is never cached and asks not to be indexed.
    let (status, headers, html) = fetch(&site, "/?s=compost").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(headers[header::CACHE_CONTROL], "no-store");
    assert_eq!(headers["x-robots-tag"], "noindex");
    assert!(
        html.contains(r#"<meta name="robots" content="noindex"#),
        "{html}"
    );
    // The query goes back into the box, escaped.
    let (_, _, html) = fetch(&site, "/?s=%3Cb%3Ecompost%3C%2Fb%3E").await;
    assert!(
        !html.contains("<b>compost</b>"),
        "the query is escaped; was:\n{html}"
    );
    assert!(
        unescape_html(&html).contains(r#"value="<b>compost</b>""#),
        "{html}"
    );

    // Unpublishing takes a post out of the results; publishing it again puts it back.
    let (status, body) = site
        .admin(
            "PUT",
            &format!("/admin/api/posts/{notes}"),
            &cookie,
            post_body(
                "Garden notes",
                "garden-notes",
                "draft",
                "Turn the compost weekly.",
            ),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    results_are(&site, "compost", &["/compost-basics"]).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn no_results_no_words_and_pages_past_the_last() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let site = boot_live(tmp.path()).await;
    let cookie = site.admin_session("editor").await;
    create(
        &site,
        &cookie,
        post_body("Leeks", "leeks", "published", "Plant in spring."),
    )
    .await;
    results_are(&site, "leeks", &["/leeks"]).await;

    let (status, _, html) = fetch(&site, "/?s=zucchini").await;
    assert_eq!(status, StatusCode::OK);
    assert!(result_links(&html).is_empty());
    assert!(html.contains("Nothing matched"), "{html}");

    let (status, _, html) = fetch(&site, "/?s=").await;
    assert_eq!(status, StatusCode::OK);
    assert!(html.contains("Type a word or two"), "{html}");

    for path in [
        "/?s=leeks&paged=2",
        "/?s=leeks&paged=0",
        "/?s=leeks&paged=two",
    ] {
        let (status, headers, _) = fetch(&site, path).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{path}");
        // No cache may keep it: one that drops the query would answer the front page with it.
        assert_eq!(headers[header::CACHE_CONTROL], "no-store", "{path}");
        assert_eq!(headers["x-robots-tag"], "noindex", "{path}");
    }
    let (status, _, _) = fetch(&site, "/?s=leeks&paged=1").await;
    assert_eq!(status, StatusCode::OK);

    // A query without `s` is still the front page.
    let (status, _, html) = fetch(&site, "/?paged=2").await;
    assert_eq!(status, StatusCode::OK);
    assert!(!html.contains("Search results"), "{html}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn api_search_and_search_content_answer_by_keyword_on_the_embedded_store() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let site = boot_live(tmp.path()).await;
    let cookie = site.admin_session("editor").await;
    let id = create(
        &site,
        &cookie,
        post_body("Beans", "beans", "published", "Runner beans climb."),
    )
    .await;
    create(
        &site,
        &cookie,
        post_body(
            "Bean secret",
            "bean-secret",
            "draft",
            "Runner beans, privately.",
        ),
    )
    .await;
    results_are(&site, "runner", &["/beans"]).await;

    let (status, _, body) = fetch(&site, "/api/search?q=runner").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let body: serde_json::Value = serde_json::from_str(&body).expect("JSON");
    assert_eq!(
        body,
        json!([{
            "id": id, "kind": "post", "slug": "beans", "url": "/beans", "title": "Beans",
            "excerpt": "Runner beans climb.", "mode": "keyword",
        }])
    );

    let token = token_for(&site.store, "agent", "editor").await;
    let found = ok(
        &site.state,
        &token,
        "search_content",
        json!({"query": "Runner"}),
    )
    .await;
    assert_eq!(found["total"], 1, "{found}");
    assert_eq!(found["words"], json!(["runner"]));
    assert_eq!(found["results"][0]["id"], id);
    assert_eq!(found["results"][0]["kind"], "post");
    assert_eq!(found["results"][0]["url"], "/beans");
    assert!(found["results"][0]["published_at"].is_string(), "{found}");

    let (refused, answer) = call(
        &site.state,
        &token,
        "search_content",
        json!({"query": "runner", "limit": 0}),
    )
    .await;
    assert!(refused, "{answer}");
    assert_eq!(answer["field"], "limit");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_result_shows_its_byline_and_categories_and_a_page_its_byline() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let store: Arc<dyn RhypeStore> =
        Arc::new(EmbeddedStore::open_in_memory().expect("open in-memory store"));
    let category = seed_taxonomy(&store, "category", true).await;
    let garden = seed_term_in(&store, category, "garden", "Garden").await;
    let site = boot_live_over(tmp.path(), store).await;
    let cookie = site.admin_session("editor").await;
    let mut body = post_body(
        "Compost basics",
        "compost-basics",
        "published",
        &"Worms do the work. ".repeat(30),
    );
    body["terms"] = json!([garden.0]);
    create(&site, &cookie, body).await;
    let (status, page) = site
        .admin(
            "POST",
            "/admin/api/pages",
            &cookie,
            json!({
                "title": "Compost policy",
                "slug": "compost-policy",
                "status": "published",
                "block_tree": post_body("", "", "", "Ours.")["block_tree"],
                "parent": null,
            }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{page}");

    // Both match in the title; which ranks first is the ranking's business.
    let html = site
        .visit_until("/?s=compost", "both results", |status, html| {
            let mut links = result_links(html);
            links.sort();
            status == StatusCode::OK && links == ["/compost-basics", "/compost-policy"]
        })
        .await;
    let doc = scraper::Html::parse_document(&html);
    let rows = scraper::Selector::parse("ol.search-results > li").expect("a valid selector");
    let row = |href: &str| -> String {
        doc.select(&rows)
            .map(|li| li.inner_html())
            .find(|li| li.contains(&format!(r#"href="{href}""#)))
            .unwrap_or_else(|| panic!("no row for {href}: {html}"))
    };
    // The post: its byline, its category filed under, and its excerpt cut at the default length.
    let post = row("/compost-basics");
    assert!(post.contains("editor"), "{post}");
    assert!(
        post.contains(r#"<a href="/category/garden" rel="category">Garden</a>"#),
        "{post}"
    );
    assert!(post.contains('…'), "{post}");
    // The page: its byline, no categories.
    let page = row("/compost-policy");
    assert!(page.contains("editor"), "{page}");
    assert!(!page.contains("Filed under"), "{page}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_store_that_cannot_answer_costs_the_results_their_byline_not_the_page() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let store = Arc::new(super::health_probes::OutageStore::new());
    let site = boot_live_over(tmp.path(), store.clone()).await;
    let cookie = site.admin_session("editor").await;
    let body = post_body("Compost basics", "compost-basics", "published", "Worms.");
    create(&site, &cookie, body).await;
    let html = results_are(&site, "compost", &["/compost-basics"]).await;
    assert!(html.contains("editor"), "{html}");

    store.down.store(true, std::sync::atomic::Ordering::SeqCst);
    let (status, _, html) = fetch(&site, "/?s=compost").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(result_links(&html), ["/compost-basics"]);
    assert!(!html.contains("editor"), "{html}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_results_page_waits_its_turn_to_read_the_store_and_is_refused_when_none_comes() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let site = boot_live(tmp.path()).await;
    let cookie = site.admin_session("editor").await;
    let body = post_body("Compost basics", "compost-basics", "published", "Worms.");
    create(&site, &cookie, body).await;
    results_are(&site, "compost", &["/compost-basics"]).await;

    let mut held = Vec::new();
    for _ in 0..ferropress_serve::search::MAX_CONCURRENT {
        held.push(site.state.search_index.read_turn().await.expect("a turn"));
    }
    let (status, headers, _) = fetch(&site, "/?s=compost").await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert!(headers.contains_key(header::RETRY_AFTER));
    // With nothing found there is nothing to read, so no turn is needed.
    let (status, _, _) = fetch(&site, "/?s=zebra").await;
    assert_eq!(status, StatusCode::OK);

    drop(held);
    results_are(&site, "compost", &["/compost-basics"]).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_match_in_a_pictures_words_shows_the_entrys_ordinary_excerpt() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let site = boot_live(tmp.path()).await;
    let cookie = site.admin_session("editor").await;
    let mut post = post_body("Digging", "digging", "published", "We dug a trench.");
    let picture = json!({"uid": "i", "children": [], "kind": {"type": "image", "media": "",
        "alt": "a wheelbarrow", "caption": [{"text": "By the greenhouse"}]}});
    let blocks = post["block_tree"]["blocks"].as_array_mut().expect("blocks");
    blocks.insert(0, picture);
    create(&site, &cookie, post).await;
    let token = token_for(&site.store, "agent", "editor").await;

    for word in ["wheelbarrow", "greenhouse"] {
        let html = results_are(&site, word, &["/digging"]).await;
        assert!(html.contains("We dug a trench."), "{html}");
        assert!(!html.contains("By the greenhouse"), "{html}");
        let (_, _, body) = fetch(&site, &format!("/api/search?q={word}")).await;
        let body: serde_json::Value = serde_json::from_str(&body).expect("JSON");
        assert_eq!(body[0]["excerpt"], "We dug a trench.", "{body}");
        let args = json!({"query": word});
        let found = ok(&site.state, &token, "search_content", args).await;
        assert_eq!(
            found["results"][0]["excerpt"], "We dug a trench.",
            "{found}"
        );
    }
}
