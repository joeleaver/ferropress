//! A page template that opts in to `recent_posts`: the page lists the site's newest published
//! posts, a template that doesn't opt in gets none (and costs nothing), and the regen loop keeps
//! a cached page's list true as posts are published, edited, unpublished and deleted.

use super::live_site::{LiveSite, paragraph};
use super::*;
use crate::content::{CachedPage, CachedRecentPosts, recent_posts_cache_key};

/// A theme whose `showcase` page template lists two recent posts as `<li>` rows with their
/// break fields, and whose `plain` page template lists none.
fn showcase_theme(dir: &Path) -> ThemeEngine {
    let theme = dir.join("showcase");
    std::fs::create_dir_all(&theme).unwrap();
    let files = [
        (
            "theme.toml",
            "id = \"showcase\"\n[page_templates]\nplain = \"Plain\"\n\
             [page_templates.showcase]\nlabel = \"Showcase\"\nrecent_posts = 2\n",
        ),
        (
            "base.html",
            "<!doctype html><html><body>{% block main %}{% endblock %}</body></html>",
        ),
        (
            "single.html",
            "{% extends \"base.html\" %}{% block main %}{{ body | safe }}{% endblock %}",
        ),
        (
            "page-wide.html",
            "{% extends \"base.html\" %}{% block main %}{{ body | safe }}{% endblock %}",
        ),
        (
            "home.html",
            "{% extends \"base.html\" %}{% block main %}home{% endblock %}",
        ),
        (
            "page-plain.html",
            "{% extends \"base.html\" %}{% block main %}<main>{{ body | safe }}</main>\
             <defined>{{ recent_posts is defined }}</defined>{% endblock %}",
        ),
        (
            "page-showcase.html",
            "{% extends \"base.html\" %}{% block main %}<main>{{ body | safe }}</main><ol>\
             {% for post in recent_posts %}<li href=\"{{ post.url }}\" more=\"{{ post.has_more }}\" \
             date=\"{{ post.dateline }}\" excerpt=\"{{ post.excerpt }}\">{{ post.title }}|<lead>{{ post.lead | safe }}</lead><body>{{ post.body | safe }}</body>\
             </li>{% endfor %}</ol><home>{{ is_home }}</home>{% endblock %}",
        ),
    ];
    for (name, source) in files {
        std::fs::write(theme.join(name), source).unwrap();
    }
    crate::themes::ThemeRegistry::load_dir(dir)
        .build("showcase")
        .expect("the theme loads")
}

/// A published post titled `title` at `slug`, published at `published_at` (epoch millis), with
/// a one-paragraph body of `text`.
async fn seed_dated_post(
    store: &Arc<dyn RhypeStore>,
    slug: &str,
    title: &str,
    published_at: i64,
    text: &str,
) -> ObjectId {
    let fields: HashMap<String, Value> = [
        ("slug", Value::String(slug.to_owned())),
        ("title", Value::String(title.to_owned())),
        (
            "status",
            Value::String(Status::Published.as_str().to_owned()),
        ),
        ("post_type", Value::String("post".to_owned())),
        ("published_at", Value::DateTime(published_at)),
        ("block_tree", paragraph(text)),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_owned(), v))
    .collect();
    store
        .create(&TypeName::from(POST_TYPE), fields)
        .await
        .expect("seeding a post")
}

/// A published page at `path` rendered with `template`.
async fn seed_templated_page(store: &Arc<dyn RhypeStore>, path: &str, template: &str) -> ObjectId {
    let id = seed_page_with_block_tree(
        store,
        path,
        Status::Published,
        match paragraph("The page's own words.") {
            Value::Json(json) => json,
            other => panic!("a paragraph is a Json tree, got {other:?}"),
        },
    )
    .await;
    let patch = HashMap::from([(
        "template".to_owned(),
        Value::String(format!("page-{template}")),
    )]);
    store
        .update(&TypeName::from(PAGE_TYPE), id, patch)
        .await
        .expect("setting the page's template");
    id
}

/// The titles of the rows a `showcase` page lists, in order.
fn listed(html: &str) -> Vec<String> {
    html.split("<li ")
        .skip(1)
        .map(|row| {
            let text = &row[row.find('>').expect("a row's tag closes") + 1..];
            text[..text.find('|').expect("a row's title ends at |")].to_owned()
        })
        .collect()
}

/// Wait until the `showcase` page at `path` lists exactly `titles`.
async fn listing(site: &LiveSite, path: &str, titles: &[&str]) -> String {
    site.html_once(path, &format!("the page lists {titles:?}"), |html| {
        listed(html) == titles
    })
    .await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_page_template_lists_the_newest_posts_and_keeps_them_true() {
    let themes = tempfile::tempdir().unwrap();
    let mut site = LiveSite::new().with_theme(showcase_theme(themes.path()));
    seed_dated_post(&site.store, "first", "First", 1_000, "First body.").await;
    let second = seed_dated_post(&site.store, "second", "Second", 2_000, "Second body.").await;
    seed_dated_post(&site.store, "third", "Third", 3_000, "Third body.").await;
    seed_templated_page(&site.store, "landing", "showcase").await;
    site.start().await;

    // The two newest, newest first, each with its whole body; the page's own text first.
    let html = site.html("/landing").await;
    assert_eq!(listed(&html), ["Third", "Second"], "{html}");
    assert!(
        html.contains("<main><p>The page's own words.</p></main><ol>"),
        "{html}"
    );
    assert!(html.contains("<body><p>Third body.</p></body>"), "{html}");
    assert!(
        html.contains("href=\"&#x2f;third\"") && html.contains("more=\"false\""),
        "{html}"
    );
    // The page's own envelope is cached as ever, and the rows beside it, once, for the count.
    assert!(
        site.cached::<CachedPage>(&cache_key("/landing"))
            .await
            .is_some()
    );
    let rows: CachedRecentPosts = site
        .cached(&recent_posts_cache_key(2))
        .await
        .expect("the rows are cached");
    assert_eq!(rows.rows.len(), 2);

    // Publishing a newer post: it heads the list, and the oldest listed drops off.
    let fourth = seed_dated_post(&site.store, "fourth", "Fourth", 4_000, "Fourth body.").await;
    listing(&site, "/landing", &["Fourth", "Third"]).await;

    // Retitling, then redating a listed post, then one that should be listed.
    site.update(
        POST_TYPE,
        fourth,
        vec![("title", Value::String("Fourth, again".into()))],
    )
    .await;
    listing(&site, "/landing", &["Fourth, again", "Third"]).await;
    site.update(
        POST_TYPE,
        second,
        vec![("published_at", Value::DateTime(5_000))],
    )
    .await;
    listing(&site, "/landing", &["Second", "Fourth, again"]).await;

    // Editing a listed post's body.
    site.update(
        POST_TYPE,
        second,
        vec![("block_tree", paragraph("Second, edited."))],
    )
    .await;
    let html = site
        .html_once("/landing", "the edited body is listed", |html| {
            html.contains("Second, edited.")
        })
        .await;
    assert_eq!(listed(&html), ["Second", "Fourth, again"]);

    // Unpublishing (a trash is the same: the post leaves the published set), then deleting.
    site.update(
        POST_TYPE,
        second,
        vec![("status", Value::String(Status::Draft.as_str().to_owned()))],
    )
    .await;
    listing(&site, "/landing", &["Fourth, again", "Third"]).await;
    site.store
        .delete(&TypeName::from(POST_TYPE), fourth)
        .await
        .expect("delete");
    listing(&site, "/landing", &["Third", "First"]).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_template_that_does_not_opt_in_gets_no_recent_posts_and_reads_none() {
    let themes = tempfile::tempdir().unwrap();
    let mut site = LiveSite::new().with_theme(showcase_theme(themes.path()));
    seed_dated_post(&site.store, "first", "First", 1_000, "First body.").await;
    seed_templated_page(&site.store, "plain-page", "plain").await;
    site.start().await;

    let html = site.html("/plain-page").await;
    assert!(html.contains("<defined>false</defined>"), "{html}");
    // Nothing was built or cached for it.
    for count in 1..=crate::page_templates::MAX_RECENT_POSTS {
        assert!(
            site.cached::<CachedRecentPosts>(&recent_posts_cache_key(count))
                .await
                .is_none(),
            "a page whose template lists no posts cached {count} of them"
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_post_with_a_break_is_listed_with_its_lead() {
    let themes = tempfile::tempdir().unwrap();
    let mut site = LiveSite::new().with_theme(showcase_theme(themes.path()));
    let id = seed_dated_post(&site.store, "broken", "Broken", 1_000, "Before.").await;
    let tree = serde_json::json!({
        "schema_version": 1,
        "blocks": [
            {"uid": "a", "kind": {"type": "paragraph", "runs": [{"text": "Before."}]}},
            {"uid": "m", "kind": {"type": "more", "text": "Read on"}},
            {"uid": "b", "kind": {"type": "paragraph", "runs": [{"text": "After."}]}}
        ]
    });
    site.update(POST_TYPE, id, vec![("block_tree", Value::Json(tree))])
        .await;
    seed_templated_page(&site.store, "landing", "showcase").await;
    site.start().await;

    let html = site.html("/landing").await;
    assert!(html.contains("more=\"true\""), "{html}");
    assert!(html.contains("<lead><p>Before.</p></lead>"), "{html}");
    assert!(
        html.contains("After."),
        "the whole body is there too: {html}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_static_front_page_with_the_template_lists_them_and_keeps_them_true() {
    let themes = tempfile::tempdir().unwrap();
    let mut site = LiveSite::new().with_theme(showcase_theme(themes.path()));
    seed_dated_post(&site.store, "first", "First", 1_000, "First body.").await;
    let second = seed_dated_post(&site.store, "second", "Second", 2_000, "Second body.").await;
    let front = seed_templated_page(&site.store, "front", "showcase").await;
    seed_setting(&site.store, "reading.show_on_front", "\"page\"").await;
    seed_setting(&site.store, "reading.page_on_front", &front.0.to_string()).await;
    site.start().await;

    // The site root is the page, rendered with its template as the one context where
    // `is_home` is true, listing the newest posts with a listing row's fields.
    let html = site.html("/").await;
    assert_eq!(listed(&html), ["Second", "First"], "{html}");
    assert!(html.contains("<home>true</home>"), "{html}");
    assert!(
        html.contains("<main><p>The page's own words.</p></main><ol>"),
        "{html}"
    );
    assert!(
        html.contains("excerpt=\"Second body.\"") && !html.contains("date=\"\""),
        "every row has its excerpt and dateline: {html}"
    );

    // Publishing, retitling and unpublishing posts reaches the cached front page.
    seed_dated_post(&site.store, "third", "Third", 3_000, "Third body.").await;
    listing(&site, "/", &["Third", "Second"]).await;
    site.update(
        POST_TYPE,
        second,
        vec![("title", Value::String("Second, again".into()))],
    )
    .await;
    listing(&site, "/", &["Third", "Second, again"]).await;
    site.update(
        POST_TYPE,
        second,
        vec![("status", Value::String(Status::Draft.as_str().to_owned()))],
    )
    .await;
    listing(&site, "/", &["Third", "First"]).await;
}
