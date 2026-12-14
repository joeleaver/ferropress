//! The posts page (`reading.page_for_posts`): beside a static front page, the posts page's path
//! serves the post listing and its `/page/{n}`, follows the page as it is renamed, unpublished
//! and republished, and follows the setting, all on a running site whose regen loop applies
//! the store's real change feed.

use super::live_site::{LiveSite, row_link};
use super::term_archives::seed_titled_post;
use super::*;
use crate::Resolved;

const FRONT_TEXT: &str = "Welcome to the front page.";
const BLOG_TEXT: &str = "This text belongs to the blog page itself.";

/// Seed a page at `path` (its last segment is the slug) titled `title`, with a one-paragraph
/// body of `text`.
async fn seed_page_at(
    store: &Arc<dyn RhypeStore>,
    path: &str,
    title: &str,
    text: &str,
    status: Status,
) -> ObjectId {
    let slug = path.rsplit('/').next().expect("a path has a last segment");
    let fields: HashMap<String, Value> = [
        ("slug", Value::String(slug.to_owned())),
        ("path", Value::String(path.to_owned())),
        ("title", Value::String(title.to_owned())),
        ("status", Value::String(status.as_str().to_owned())),
        ("block_tree", super::live_site::paragraph(text)),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_owned(), v))
    .collect();
    store
        .create(&TypeName::from(PAGE_TYPE), fields)
        .await
        .expect("seeding a page must succeed")
}

/// A site with a static front page, a posts page at `/blog` titled "Blog", one post per
/// listing page and three published posts (`p3` newest). Returns it started, with the posts
/// page's id and the `reading.page_for_posts` setting row's id.
async fn site_with_posts_page() -> (LiveSite, ObjectId, ObjectId) {
    let mut site = LiveSite::new();
    let front = seed_page_at(&site.store, "home", "Home", FRONT_TEXT, Status::Published).await;
    let blog = seed_page_at(&site.store, "blog", "Blog", BLOG_TEXT, Status::Published).await;
    for (slug, title) in [("p1", "Post One"), ("p2", "Post Two"), ("p3", "Post Three")] {
        seed_titled_post(&site.store, slug, title, Status::Published).await;
    }
    seed_setting(&site.store, "reading.show_on_front", "\"page\"").await;
    seed_setting(&site.store, "reading.page_on_front", &front.0.to_string()).await;
    seed_setting(&site.store, "reading.posts_per_page", "1").await;
    seed_setting(&site.store, "site.url", "\"https://example.com\"").await;
    let setting = seed_setting(&site.store, "reading.page_for_posts", &blog.0.to_string()).await;
    site.start().await;
    (site, blog, setting)
}

fn is_listing(html: &str) -> bool {
    html.contains("data-fp-rows") && !html.contains(BLOG_TEXT)
}

/// The posts page's path lists the posts (never the page's own body), page 2 is the next
/// slice, the canonical URL and the pager point at the posts page, and both pages are cached
/// under the home-pagination subtree. The front page stays the static page.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_posts_page_serves_the_paginated_listing() {
    let (site, _blog, _setting) = site_with_posts_page().await;

    let front = site.html("/").await;
    assert!(
        front.contains(FRONT_TEXT),
        "the front stays static:\n{front}"
    );

    let page1 = site.html("/blog").await;
    assert!(is_listing(&page1), "/blog is the listing:\n{page1}");
    assert!(page1.contains(&row_link("/p3", "Post Three")), "{page1}");
    assert!(!page1.contains("Post Two"), "one post per page:\n{page1}");
    assert!(
        page1.contains("<title>Blog — "),
        "titled by the page:\n{page1}"
    );
    assert!(
        page1.contains("https:&#x2f;&#x2f;example.com&#x2f;blog\""),
        "page 1 is canonical to /blog:\n{page1}"
    );
    assert!(
        page1.contains("&#x2f;blog&#x2f;page&#x2f;2"),
        "the pager's older link is /blog/page/2:\n{page1}"
    );
    assert_eq!(
        site.html("/blog/").await,
        page1,
        "a trailing slash is the same page"
    );

    let page2 = site.html("/blog/page/2").await;
    assert!(page2.contains(&row_link("/p2", "Post Two")), "{page2}");
    assert!(
        page2.contains("<title>Blog — Ferropress — Page 2</title>"),
        "titled like an archive's page 2:\n{page2}"
    );
    assert!(page2.contains("https:&#x2f;&#x2f;example.com&#x2f;blog&#x2f;page&#x2f;2\""));
    assert!(matches!(
        site.serve("/blog/page/4").await,
        Resolved::NotFound
    ));

    assert!(
        site.blobs
            .exists(&crate::posts_listing_cache_key(1))
            .await
            .unwrap()
    );
    assert!(
        site.blobs
            .exists(&crate::posts_listing_cache_key(2))
            .await
            .unwrap()
    );
    // The root does not paginate beside a static front page (the HTTP layer redirects its
    // `/page/{n}` to the posts page's).
    assert!(matches!(site.serve("/page/2").await, Resolved::NotFound));
}

/// A post published after the listing was cached shows up on it: a post change evicts the
/// home-pagination subtree the posts page's listing lives in.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_new_post_reaches_the_cached_posts_page() {
    let (site, _blog, _setting) = site_with_posts_page().await;
    assert!(!site.html("/blog").await.contains("Post Four"));

    seed_titled_post(&site.store, "p4", "Post Four", Status::Published).await;

    site.html_once("/blog", "the new post is listed", |html| {
        html.contains(&row_link("/p4", "Post Four"))
    })
    .await;
}

/// Renaming the posts page moves the listing to its new path, page 2 included; the old path
/// is the listing no more (the admin records the old → new redirect for it).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_listing_follows_a_renamed_posts_page() {
    let (site, blog, _setting) = site_with_posts_page().await;
    assert!(is_listing(&site.html("/blog").await));

    site.update(
        PAGE_TYPE,
        blog,
        vec![
            ("slug", Value::String("journal".to_owned())),
            ("path", Value::String("news/journal".to_owned())),
        ],
    )
    .await;

    let moved = site
        .html_once("/news/journal", "the listing moved", is_listing)
        .await;
    assert!(moved.contains("https:&#x2f;&#x2f;example.com&#x2f;news&#x2f;journal\""));
    assert!(site.html("/news/journal/page/2").await.contains("Post Two"));
    assert!(matches!(site.serve("/blog").await, Resolved::NotFound));
    assert!(matches!(
        site.serve("/blog/page/2").await,
        Resolved::NotFound
    ));
}

/// Unpublishing the posts page leaves the listing without an address (its path is an
/// unpublished page, a 404); publishing it again brings the listing back.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_unpublished_posts_page_takes_the_listing_down_until_republished() {
    let (site, blog, _setting) = site_with_posts_page().await;
    assert!(is_listing(&site.html("/blog").await));

    let draft = Value::String(Status::Draft.as_str().to_owned());
    site.update(PAGE_TYPE, blog, vec![("status", draft)]).await;
    super::live_site::wait_until("the unpublished posts page is gone", || async {
        matches!(site.serve("/blog").await, Resolved::NotFound).then_some(())
    })
    .await;
    assert!(matches!(
        site.serve("/blog/page/2").await,
        Resolved::NotFound
    ));
    assert!(
        site.html("/").await.contains(FRONT_TEXT),
        "the front is untouched"
    );

    let published = Value::String(Status::Published.as_str().to_owned());
    site.update(PAGE_TYPE, blog, vec![("status", published)])
        .await;
    site.html_once("/blog", "the listing is back", is_listing)
        .await;
}

/// Clearing the setting turns the posts page back into an ordinary page at its path; naming
/// it again makes it the listing again. No cached listing page has to be evicted for either.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_listing_follows_the_setting() {
    let (site, blog, setting) = site_with_posts_page().await;
    assert!(is_listing(&site.html("/blog").await));

    let set =
        |value: String| site.update(SETTING_TYPE, setting, vec![("value", Value::String(value))]);
    set("null".to_owned()).await;
    site.html_once("/blog", "the page is a single again", |html| {
        html.contains(BLOG_TEXT)
    })
    .await;
    assert!(matches!(
        site.serve("/blog/page/2").await,
        Resolved::NotFound
    ));

    set(blog.0.to_string()).await;
    site.html_once("/blog", "the page is the listing again", is_listing)
        .await;
}

/// With the homepage showing the latest posts, the posts page is ignored (as in WordPress):
/// its path is the page, and the root keeps the listing.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_posts_page_needs_a_static_front_page() {
    let mut site = LiveSite::new();
    let blog = seed_page_at(&site.store, "blog", "Blog", BLOG_TEXT, Status::Published).await;
    seed_titled_post(&site.store, "p1", "Post One", Status::Published).await;
    seed_setting(&site.store, "reading.show_on_front", "\"posts\"").await;
    seed_setting(&site.store, "reading.page_for_posts", &blog.0.to_string()).await;
    site.start().await;

    assert!(site.html("/blog").await.contains(BLOG_TEXT));
    let front = site.html("/").await;
    assert!(front.contains(&row_link("/p1", "Post One")), "{front}");
}

/// A static front page that is unset falls back to the galley at the root; with a posts page,
/// that galley's own address is the posts page's (canonical and pager), so the two copies
/// don't compete.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_root_fallback_galley_points_at_the_posts_page() {
    let mut site = LiveSite::new();
    let blog = seed_page_at(&site.store, "blog", "Blog", BLOG_TEXT, Status::Published).await;
    for (slug, title) in [("p1", "Post One"), ("p2", "Post Two")] {
        seed_titled_post(&site.store, slug, title, Status::Published).await;
    }
    seed_setting(&site.store, "reading.show_on_front", "\"page\"").await;
    seed_setting(&site.store, "reading.posts_per_page", "1").await;
    seed_setting(&site.store, "reading.page_for_posts", &blog.0.to_string()).await;
    site.start().await;

    let front = site.html("/").await;
    assert!(front.contains(&row_link("/p2", "Post Two")), "{front}");
    assert!(
        front.contains("href=\"&#x2f;blog\""),
        "canonical /blog:\n{front}"
    );
    assert!(front.contains("&#x2f;blog&#x2f;page&#x2f;2"), "{front}");
    assert!(is_listing(&site.html("/blog").await));
}
