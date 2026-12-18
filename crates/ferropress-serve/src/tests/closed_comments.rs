//! An entry's `comments_open` setting on the way to the reader: closing or reopening
//! comments reaches the cached page and the cached listing (the example theme's use of it
//! is tested in `themes::comments_open_tests`). The site's setting reaches both too, read
//! live over the cached envelopes, which keep each entry's own setting.

use super::live_site::LiveSite;
use super::*;
use crate::content::{CachedFront, CachedPage};
use crate::themes::ThemeRegistry;
use ferropress_core::comments_open::SITE_COMMENTS_OPEN_KEY;

/// The first listing row's `comments_open` in the cached front page, `None` while the
/// front page is not cached as a galley.
async fn first_row_open(site: &LiveSite) -> Option<bool> {
    match site.cached::<CachedFront>(&cache_key("/")).await? {
        CachedFront::Galley { rows, .. } => rows.first().map(|r| r.comments_open),
        _ => None,
    }
}

/// Closing comments on a published post reaches its cached page and the cached front-page
/// listing that shows it; reopening them reaches both again. Readers between the saves
/// fill the cache, so each step proves the regen loop rewrote or evicted what was there.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn closing_and_reopening_comments_reaches_the_cached_page_and_listing() {
    let mut site = LiveSite::new();
    let id = seed_post(&site.store, SLUG, Status::Published).await;
    site.start().await;
    let path = format!("/{SLUG}");
    let key = cache_key(&path);

    // Readers cache the post and the front page with comments open (nothing stored).
    site.html(&path).await;
    site.html("/").await;
    let page: CachedPage = site.cached(&key).await.expect("the read cached the page");
    assert!(
        page.comments_open,
        "an entry without the field takes comments"
    );
    assert_eq!(first_row_open(&site).await, Some(true));

    for open in [false, true] {
        site.update(POST_TYPE, id, vec![("comments_open", Value::Bool(open))])
            .await;
        // The permalink is rewritten (or evicted and filled again by a reader).
        super::live_site::wait_until("the cached page carries the new setting", || async {
            site.html(&path).await;
            site.cached::<CachedPage>(&key)
                .await
                .filter(|p| p.comments_open == open)
        })
        .await;
        super::live_site::wait_until("the cached listing carries the new setting", || async {
            site.html("/").await;
            (first_row_open(&site).await == Some(open)).then_some(())
        })
        .await;
    }
}

/// The bundled example theme, with a marker in `single.html` that prints `comments_open`
/// (its `home.html` already links open rows to their comments).
fn probe_theme(dir: &std::path::Path) -> ThemeEngine {
    let example = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/themes");
    copy_dir(&example.join("minimal"), &dir.join("minimal"));
    let single = dir.join("minimal/single.html");
    let source = std::fs::read_to_string(&single).expect("read single.html");
    let marked = source.replacen(
        "<div id=\"fp-comments\">",
        "<p data-probe-open=\"{{ comments_open }}\"></p><div id=\"fp-comments\">",
        1,
    );
    assert_ne!(marked, source, "the example single.html mounts the island");
    std::fs::write(&single, marked).expect("write single.html");
    ThemeRegistry::load_dir(dir)
        .build("minimal")
        .expect("the probe theme builds")
}

/// Copy the directory tree at `from` to `to`.
fn copy_dir(from: &std::path::Path, to: &std::path::Path) {
    std::fs::create_dir_all(to).expect("create dir");
    for entry in std::fs::read_dir(from).expect("read dir") {
        let entry = entry.expect("dir entry");
        let target = to.join(entry.file_name());
        if entry.file_type().expect("file type").is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), &target).expect("copy file");
        }
    }
}

/// Closing comments site-wide reaches a post's cached page and the cached listing that
/// shows it, with nothing rebuilt: the envelopes keep the entry's own (open) setting, and
/// the theme's `comments_open` turns false over them. Reopening the site turns it back.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_site_setting_reaches_cached_pages_without_rebuilding_them() {
    let themes = tempfile::tempdir().expect("tempdir");
    let mut site = LiveSite::new().with_theme(probe_theme(themes.path()));
    seed_post(&site.store, SLUG, Status::Published).await;
    site.start().await;
    let path = format!("/{SLUG}");
    let open_marker = "data-probe-open=\"true\"";
    let closed_marker = "data-probe-open=\"false\"";
    let row_link = format!("&#x2f;{SLUG}#fp-comments\">Leave a comment</a>");

    // Readers cache the post and the front page with comments open.
    assert!(site.html(&path).await.contains(open_marker));
    assert!(site.html("/").await.contains(&row_link));
    assert_eq!(first_row_open(&site).await, Some(true));

    let setting = seed_setting(&site.store, SITE_COMMENTS_OPEN_KEY, "false").await;
    site.html_once(&path, "the page says closed", |h| h.contains(closed_marker))
        .await;
    site.html_once("/", "the row loses its comment link", |h| {
        !h.contains(&row_link)
    })
    .await;
    let page: CachedPage = site
        .cached(&cache_key(&path))
        .await
        .expect("the page is still cached");
    assert!(
        page.comments_open,
        "the envelope keeps the entry's own setting"
    );
    assert_eq!(first_row_open(&site).await, Some(true));

    site.update(
        ferropress_core::SETTING_TYPE,
        setting,
        vec![("value", Value::String("true".to_owned()))],
    )
    .await;
    site.html_once(&path, "the page says open again", |h| {
        h.contains(open_marker)
    })
    .await;
    site.html_once("/", "the row links to its comments again", |h| {
        h.contains(&row_link)
    })
    .await;
}
