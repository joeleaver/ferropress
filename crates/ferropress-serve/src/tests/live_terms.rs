//! Term membership through the live regen loop: a tag added to a published post, a post
//! added to a term, a term moved under another. Links emit no change event, so each test
//! makes the writes in the order the admin makes them (links first, then the settling
//! scalar write) and proves every page a reader can reach shows the new membership.

use super::live_site::{LiveSite, row_link};
use super::*;

const RUST_CHIP: &str = r#"<a class="chip" href="&#x2f;tag&#x2f;rust">Rust</a>"#;

/// Bump a term's `meta`, the settling write the admin makes after a term's own links.
async fn touch_term(site: &LiveSite, term: ObjectId, rev: i64) {
    site.update(
        ferropress_core::TERM_TYPE,
        term,
        vec![("meta", Value::Json(serde_json::json!({ "_rev": rev })))],
    )
    .await;
}

/// Bump a post's `updated_at`, the settling write an admin save ends with.
async fn touch_post(site: &LiveSite, post: ObjectId, at: i64) {
    site.update(POST_TYPE, post, vec![("updated_at", Value::DateTime(at))])
        .await;
}

/// The index of `needle` in `html`, panicking with the page when it is missing.
fn position(html: &str, needle: &str) -> usize {
    html.find(needle)
        .unwrap_or_else(|| panic!("{needle:?} is missing from:\n{html}"))
}

/// Saving a published post with a new inline tag (the admin creates the term, settles it,
/// links the post, then writes the post) shows the tag's chip on the post's page and on the
/// front page, and lists the post on the new tag's archive. All three pages were cached
/// before the save.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_tag_added_to_a_published_post_shows_on_every_page() {
    let mut site = LiveSite::new();
    let post = seed_post(&site.store, SLUG, Status::Published).await;
    site.start().await;
    let path = format!("/{SLUG}");
    for cached in [path.as_str(), "/"] {
        let html = site.html(cached).await;
        assert!(!html.contains("class=\"chip\""), "{cached} starts chipless");
    }

    let term = seed_term(&site.store, "tag", "rust", "Rust").await;
    touch_term(&site, term, 1).await;
    link_term(&site.store, post, term).await;
    touch_post(&site, post, 1_700_000_000_000).await;

    site.html_once(&path, "the post page shows the new chip", |html| {
        html.contains(RUST_CHIP)
    })
    .await;
    // The post's change evicted the front page and every archive, so they rebuild now.
    let home = site.html("/").await;
    assert!(home.contains(RUST_CHIP), "front page:\n{home}");
    let archive = site.html("/tag/rust").await;
    assert!(
        archive.contains(&row_link("/hello-world", "Hello World")),
        "tag archive:\n{archive}"
    );
}

/// Publishing a second post into a term reshapes that term's cached archive: the reader
/// gets the archive listing both posts, newest first, instead of the cached one-post page.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_post_published_into_a_term_joins_its_cached_archive() {
    let mut site = LiveSite::new();
    let term = seed_term(&site.store, "category", "news", "News").await;
    let first = seed_titled_post(&site.store, "first", "First", Status::Published).await;
    link_term(&site.store, first, term).await;
    site.start().await;

    let before = site.html("/category/news").await;
    assert!(before.contains(&row_link("/first", "First")));
    assert!(!before.contains("Second"));
    assert!(
        site.cached::<crate::content::CachedTermArchive>(&crate::archive_cache_key(
            "category/news",
            1
        ))
        .await
        .is_some(),
        "the archive is cached before the second post"
    );

    // The admin's create: the post, its links, then the settling write.
    let second = seed_titled_post(&site.store, "second", "Second", Status::Published).await;
    link_term(&site.store, second, term).await;
    touch_post(&site, second, 1_700_000_000_000).await;

    let after = site
        .html_once(
            "/category/news",
            "the archive lists the second post",
            |html| html.contains(&row_link("/second", "Second")),
        )
        .await;
    assert!(
        position(&after, "&#x2f;second") < position(&after, "&#x2f;first"),
        "the newer post leads the archive:\n{after}"
    );
}

/// Moving a term under another (a link-only edit the admin settles with a Term write)
/// rolls the moved term's posts up into the new parent's cached archive. Only archives are
/// evicted: the post permalinks and the front page stay cached, since term chips resolve
/// live.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_term_moved_under_another_rolls_up_into_its_cached_archive() {
    let mut site = LiveSite::new();
    let news = seed_term(&site.store, "category", "news", "News").await;
    // A second root in the SAME taxonomy, moved under `news` below.
    let rust = seed_child_term(&site.store, news, "rust", "Rust").await;
    let parent_edge = Edge {
        type_name: TypeName::from(ferropress_core::TERM_TYPE),
        id: rust,
        field: "parent".to_owned(),
    };
    site.store
        .unlink(&parent_edge, news)
        .await
        .expect("make rust a root term");
    let a = seed_titled_post(&site.store, "about-news", "About News", Status::Published).await;
    link_term(&site.store, a, news).await;
    let b = seed_titled_post(&site.store, "about-rust", "About Rust", Status::Published).await;
    link_term(&site.store, b, rust).await;
    site.start().await;

    let before = site.html("/category/news").await;
    assert!(before.contains("About News"));
    assert!(!before.contains("About Rust"), "rust is not under news yet");
    site.html("/about-rust").await;
    site.html("/").await;
    let permalink = site.blobs.get(&cache_key("/about-rust")).await.unwrap();
    let front = site.blobs.get(&cache_key("/")).await.unwrap();

    site.store
        .link(&parent_edge, news, HashMap::new())
        .await
        .expect("move rust under news");
    touch_term(&site, rust, 1).await;

    site.html_once(
        "/category/news",
        "the news archive rolls up rust's post",
        |html| html.contains(&row_link("/about-rust", "About Rust")),
    )
    .await;
    assert!(
        site.html("/category/news/rust")
            .await
            .contains("About Rust")
    );
    assert_eq!(
        site.blobs.get(&cache_key("/about-rust")).await.unwrap(),
        permalink,
        "a term change must leave the post permalink cached"
    );
    assert_eq!(
        site.blobs.get(&cache_key("/")).await.unwrap(),
        front,
        "a term change must leave the front page cached"
    );
}

/// A term change re-slices EVERY cached page of an archive, not just page 1: with one post
/// per page, moving a term under `news` puts its post on news's page 2, which was cached
/// showing another post before the move.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_term_change_reslices_a_cached_archive_page_2() {
    let mut site = LiveSite::new();
    seed_setting(&site.store, "reading.posts_per_page", "1").await;
    let news = seed_term(&site.store, "category", "news", "News").await;
    let rust = seed_child_term(&site.store, news, "rust", "Rust").await;
    let parent_edge = Edge {
        type_name: TypeName::from(ferropress_core::TERM_TYPE),
        id: rust,
        field: "parent".to_owned(),
    };
    site.store
        .unlink(&parent_edge, news)
        .await
        .expect("make rust a root term");
    // Publish dates (seeded explicitly, as an import would) order them newest first:
    // news-two, about-rust, about-news.
    let dated = [
        ("about-news", "About News", news, 1_000),
        ("about-rust", "About Rust", rust, 2_000),
        ("news-two", "News Two", news, 3_000),
    ];
    for (slug, title, term, published_at) in dated {
        let id = seed_titled_post(&site.store, slug, title, Status::Published).await;
        site.update(
            POST_TYPE,
            id,
            vec![("published_at", Value::DateTime(published_at))],
        )
        .await;
        link_term(&site.store, id, term).await;
    }
    site.start().await;

    let before = site.html("/category/news/page/2").await;
    assert!(before.contains(&row_link("/about-news", "About News")));
    assert!(
        site.blobs
            .exists(&crate::archive_cache_key("category/news", 2))
            .await
            .unwrap(),
        "page 2 was cached before the move"
    );

    site.store
        .link(&parent_edge, news, HashMap::new())
        .await
        .expect("move rust under news");
    touch_term(&site, rust, 1).await;

    let after = site
        .html_once(
            "/category/news/page/2",
            "news's page 2 shows the rolled-up rust post",
            |html| html.contains(&row_link("/about-rust", "About Rust")),
        )
        .await;
    assert!(
        !after.contains("About News"),
        "the old page 2 row moved to page 3:\n{after}"
    );
}
