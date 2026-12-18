//! An entry's `comments_open` setting on the way to the reader: closing or reopening
//! comments reaches the cached page and the cached listing (the example theme's use of it
//! is tested in `themes::comments_open_tests`).

use super::live_site::LiveSite;
use super::*;
use crate::content::{CachedFront, CachedPage};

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
