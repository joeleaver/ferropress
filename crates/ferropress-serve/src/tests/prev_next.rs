//! A post's `older` and `newer` links: the posts on either side of it in the listing's order
//! (published date descending, id descending), published posts only, null on a page. They are
//! composed live from the content index, so every change to a post shows on its old and new
//! neighbours' pages at once while those pages' cached envelopes stay as they were: nothing
//! else is rebuilt.
//!
//! The pages are served through the example theme, which links both (`.post-nav`).

use super::feeds::seed_feed_post;
use super::live_site::LiveSite;
use super::term_archives::seed_titled_post;
use super::*;
use crate::content::CachedPage;
use crate::scheduled::{ManualScheduler, ScheduledPublisher};
use crate::{Clock, ManualTime};

const DAY: i64 = 86_400_000;
/// 2024-03-01T12:00:00Z.
const MAR_1: i64 = 1_709_294_400_000;

/// A published post `slug`, titled after it, dated `day` days after [`MAR_1`].
async fn post(store: &Arc<dyn RhypeStore>, slug: &str, day: i64) -> ObjectId {
    seed_feed_post(store, slug, &title_of(slug), &format!("u-{slug}"), at(day)).await
}

fn at(day: i64) -> i64 {
    MAR_1 + day * DAY
}

fn title_of(slug: &str) -> String {
    format!("Post {}", slug.to_uppercase())
}

/// A site served through the example theme, whose single page links `older` and `newer`.
fn site() -> LiveSite {
    let theme =
        crate::themes::ThemeRegistry::load_dir(&super::external_theme::example_themes_dir())
            .build("minimal")
            .expect("the example theme builds");
    LiveSite::new().with_theme(theme)
}

/// One neighbour link as the example theme renders it: `(href, text)`.
type Link = (String, String);

/// The page's `older` and `newer` links.
fn links(html: &str) -> (Option<Link>, Option<Link>) {
    (link(html, "post-nav__older"), link(html, "post-nav__newer"))
}

fn link(html: &str, class: &str) -> Option<Link> {
    let start = html.find(&format!(r#"<a class="{class}" href=""#))?;
    let rest = &html[start..];
    let href_at = rest.find("href=\"")? + "href=\"".len();
    let href = &rest[href_at..href_at + rest[href_at..].find('"')?];
    let text_at = rest.find("</span>")? + "</span>".len();
    let text = &rest[text_at..text_at + rest[text_at..].find("</a>")?];
    Some((href.replace("&#x2f;", "/"), text.to_owned()))
}

/// The link to post `slug` as its neighbours show it.
fn to(slug: &str) -> Option<Link> {
    Some((format!("/{slug}"), title_of(slug)))
}

/// The links on `/slug`'s page once they are `want`, re-serving while the regen loop catches up.
async fn wait_links(site: &LiveSite, slug: &str, want: (Option<Link>, Option<Link>)) {
    let path = format!("/{slug}");
    let what = format!("{path} links older {:?} and newer {:?}", want.0, want.1);
    site.html_once(&path, &what, |html| links(html) == want)
        .await;
}

/// Set a post's status, as an admin save does.
async fn set_status(site: &LiveSite, id: ObjectId, status: Status) {
    site.update(
        POST_TYPE,
        id,
        vec![("status", Value::String(status.as_str().to_owned()))],
    )
    .await;
}

#[tokio::test]
async fn each_post_links_the_posts_beside_it_in_listing_order() {
    let mut site = site();
    post(&site.store, "a", 0).await;
    post(&site.store, "b", 5).await;
    post(&site.store, "c", 9).await;
    // Neither a draft nor a page is a neighbour, and a page has none.
    let draft = seed_titled_post(&site.store, "draft", "Draft", Status::Draft).await;
    site.update(
        POST_TYPE,
        draft,
        vec![("published_at", Value::DateTime(at(7)))],
    )
    .await;
    seed_page(&site.store, "about", Status::Published, "About.").await;
    crate::backfill_page_paths(&site.store)
        .await
        .expect("the page gets its path");
    site.load().await;

    assert_eq!(links(&site.html("/a").await), (None, to("b")));
    assert_eq!(links(&site.html("/b").await), (to("a"), to("c")));
    assert_eq!(links(&site.html("/c").await), (to("b"), None));
    let page = site.html("/about").await;
    assert!(!page.contains("post-nav"), "a page links no posts:\n{page}");
}

/// An envelope cached before it carried the post's id cannot place the post, so it is
/// rejected and the page is rebuilt on its next read, links and all.
#[tokio::test]
async fn an_envelope_cached_without_an_id_is_rebuilt() {
    let mut site = site();
    post(&site.store, "a", 0).await;
    let b = post(&site.store, "b", 5).await;
    site.load().await;
    let key = cache_key("/b");
    let legacy = serde_json::json!({
        "title": "Post B", "excerpt": "", "published_at": at(5), "author_id": null,
        "featured": null, "is_post": true, "summary": "", "seo": null,
        "body": "<p>LEGACY BODY</p>", "body_format": crate::content::BODY_FORMAT
    });
    assert!(serde_json::from_value::<CachedPage>(legacy.clone()).is_err());
    site.blobs
        .put(&key, serde_json::to_vec(&legacy).expect("serializes"))
        .await
        .expect("seed the legacy envelope");

    let html = site.html("/b").await;
    assert!(
        !html.contains("LEGACY BODY"),
        "the legacy envelope was served:\n{html}"
    );
    assert_eq!(links(&html), (to("a"), None));
    let rebuilt: CachedPage = site
        .cached(&key)
        .await
        .expect("the read re-cached the page");
    assert_eq!(
        rebuilt.id, b.0,
        "the rebuilt envelope carries the post's id"
    );
}

/// Posts published at the same instant list the higher id first, as the listing does.
#[tokio::test]
async fn equal_dates_order_by_id_descending() {
    let mut site = site();
    post(&site.store, "a", 0).await;
    let first = post(&site.store, "first", 5).await;
    let second = post(&site.store, "second", 5).await;
    assert!(second.0 > first.0, "ids grow with creation");
    post(&site.store, "c", 9).await;
    site.load().await;

    // Listing, newest first: c, second, first, a.
    assert_eq!(links(&site.html("/second").await), (to("first"), to("c")));
    assert_eq!(links(&site.html("/first").await), (to("a"), to("second")));
    assert_eq!(links(&site.html("/a").await), (None, to("first")));
    assert_eq!(links(&site.html("/c").await), (to("second"), None));
}

/// Publishing, retitling, readdressing, redating, unpublishing, republishing and trashing a
/// post each move its old and new neighbours' links, through the regen loop, while their
/// cached pages stay the envelopes the first readers cached.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn every_change_to_a_post_moves_its_neighbours_links() {
    let mut site = site();
    post(&site.store, "a", 0).await;
    post(&site.store, "b", 5).await;
    post(&site.store, "c", 9).await;
    let d = seed_titled_post(&site.store, "d", &title_of("d"), Status::Draft).await;
    site.update(POST_TYPE, d, vec![("published_at", Value::DateTime(at(7)))])
        .await;
    site.start().await;

    // First readers cache every page. Each cached body is then swapped for a sentinel, which
    // only a rebuild of that page would replace.
    let mut cached = Vec::new();
    for slug in ["a", "b", "c"] {
        let path = format!("/{slug}");
        site.html(&path).await;
        let key = cache_key(&path);
        let mut page: CachedPage = site.cached(&key).await.expect("the read cached the page");
        page.body = format!("<p>SENTINEL {slug}</p>");
        // Written as a render's fill is, at the cache's clock, so only an eviction hides it.
        let planted = site
            .engine
            .prerender_cache()
            .begin_render()
            .fill(&key, serde_json::to_vec(&page).expect("serializes"))
            .await
            .expect("plant the sentinel");
        assert!(planted, "the sentinel replaces the read's fill");
        cached.push((key, page));
    }
    assert_eq!(links(&site.html("/b").await), (to("a"), to("c")));

    // Published between b and c.
    set_status(&site, d, Status::Published).await;
    wait_links(&site, "b", (to("a"), to("d"))).await;
    wait_links(&site, "c", (to("d"), None)).await;
    wait_links(&site, "d", (to("b"), to("c"))).await;

    // Retitled.
    site.update(
        POST_TYPE,
        d,
        vec![("title", Value::String("Renamed".to_owned()))],
    )
    .await;
    let renamed = Some(("/d".to_owned(), "Renamed".to_owned()));
    wait_links(&site, "b", (to("a"), renamed)).await;
    site.update(POST_TYPE, d, vec![("title", Value::String(title_of("d")))])
        .await;

    // Readdressed: the neighbours link its new address.
    site.update(POST_TYPE, d, vec![("slug", Value::String("d2".to_owned()))])
        .await;
    let moved = Some(("/d2".to_owned(), title_of("d")));
    wait_links(&site, "b", (to("a"), moved.clone())).await;
    wait_links(&site, "c", (moved.clone(), None)).await;

    // Redated to before a: b and c close up, and a gains it as older.
    site.update(
        POST_TYPE,
        d,
        vec![("published_at", Value::DateTime(at(-3)))],
    )
    .await;
    wait_links(&site, "b", (to("a"), to("c"))).await;
    wait_links(&site, "c", (to("b"), None)).await;
    wait_links(&site, "a", (moved.clone(), to("b"))).await;

    // Unpublished: gone from a's page.
    set_status(&site, d, Status::Draft).await;
    wait_links(&site, "a", (None, to("b"))).await;

    // Republished, then trashed.
    set_status(&site, d, Status::Published).await;
    wait_links(&site, "a", (moved, to("b"))).await;
    set_status(&site, d, Status::Trashed).await;
    wait_links(&site, "a", (None, to("b"))).await;

    // None of a, b or c was rebuilt or evicted: their links are composed per request.
    for (key, page) in cached {
        let now: CachedPage = site.cached(&key).await.expect("still cached");
        assert_eq!(now, page, "{key:?} was rebuilt");
    }
    assert!(site.html("/b").await.contains("SENTINEL b"));
}

/// A scheduled post is no neighbour until the scheduler publishes it at its date.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_scheduled_post_joins_its_neighbours_when_it_goes_live() {
    let mut site = site();
    post(&site.store, "a", 0).await;
    post(&site.store, "b", 5).await;
    let later = seed_titled_post(&site.store, "later", &title_of("later"), Status::Scheduled).await;
    site.update(
        POST_TYPE,
        later,
        vec![("published_at", Value::DateTime(at(8)))],
    )
    .await;
    site.start().await;

    let time = ManualTime::at(at(6));
    let scheduler = ManualScheduler::new();
    let publisher = ScheduledPublisher::new(
        Arc::clone(&site.store),
        Arc::new(scheduler.clone()),
        Clock::manual(&time),
    );
    publisher
        .sync(POST_TYPE, later, Status::Scheduled, Some(at(8)))
        .await
        .expect("the schedule arms");
    assert_eq!(links(&site.html("/b").await), (to("a"), None));

    time.set(at(8));
    assert_eq!(scheduler.run_due(at(8)).await, 1, "the publish fires");
    wait_links(&site, "b", (to("a"), to("later"))).await;
    wait_links(&site, "later", (to("b"), None)).await;
}
