//! Pagination's evictions: a `posts_per_page` or `show_on_front` change, and a post change,
//! evict the cached pages beyond the first that they reshape.

use super::*;

/// `reading.posts_per_page` moves EVERY paginated listing's boundaries — home pages beyond 1
/// AND every term archive (both slice on this same live value) — so its change must evict
/// both subtrees, not just page 1's own key.
#[tokio::test]
async fn posts_per_page_change_evicts_home_pagination_and_term_archives() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, blobs, _theme) = boot(tmp.path());
    seed_term(&store, "category", "fiction", "Fiction").await;

    let front_key = cache_key("/");
    let home_p2_key = crate::home_page_cache_key(2);
    let archive_p1_key = crate::archive_cache_key("category/fiction", 1);
    let archive_p2_key = crate::archive_cache_key("category/fiction", 2);
    for key in [&front_key, &home_p2_key, &archive_p1_key, &archive_p2_key] {
        blobs.put(key, b"cached".to_vec()).await.unwrap();
    }

    let settings = SiteSettings::defaults();
    let engine = ServeEngine::new(
        Arc::clone(&store),
        Arc::clone(&blobs),
        Arc::new(NoCustomBlocks),
    )
    .with_settings(SettingsHandle::new(settings));
    engine
        .apply_change(&setting_change_with_key(
            ChangeKind::Update,
            "reading.posts_per_page",
        ))
        .await
        .expect("apply posts_per_page change");

    for key in [&front_key, &home_p2_key, &archive_p1_key, &archive_p2_key] {
        assert!(
            !blobs.exists(key).await.unwrap(),
            "reading.posts_per_page must evict {key:?} (every boundary moves)"
        );
    }
}

/// A `show_on_front`/`page_on_front` change reshapes ONLY what page 1 shows — it must evict
/// home pagination (any previously-cached later page could now be meaningless) but must NOT
/// touch term archives, which don't depend on the front's configuration at all.
#[tokio::test]
async fn show_on_front_change_evicts_home_pagination_but_not_archives() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, blobs, _theme) = boot(tmp.path());
    seed_term(&store, "category", "fiction", "Fiction").await;

    let home_p2_key = crate::home_page_cache_key(2);
    let archive_p1_key = crate::archive_cache_key("category/fiction", 1);
    for key in [&home_p2_key, &archive_p1_key] {
        blobs.put(key, b"cached".to_vec()).await.unwrap();
    }

    let settings = SiteSettings::defaults();
    let engine = ServeEngine::new(
        Arc::clone(&store),
        Arc::clone(&blobs),
        Arc::new(NoCustomBlocks),
    )
    .with_settings(SettingsHandle::new(settings));
    engine
        .apply_change(&setting_change_with_key(
            ChangeKind::Update,
            "reading.show_on_front",
        ))
        .await
        .expect("apply show_on_front change");

    assert!(
        !blobs.exists(&home_p2_key).await.unwrap(),
        "show_on_front must evict home pagination"
    );
    assert!(
        blobs.exists(&archive_p1_key).await.unwrap(),
        "show_on_front must NOT touch term archives — they don't depend on the front's config"
    );
}

/// A published-Post change re-slices EVERY home page boundary (a post joining/leaving the
/// galley shifts what every later page shows), so it must evict home pagination ALONGSIDE the
/// existing front-key + term-archive evictions.
#[tokio::test]
async fn a_post_change_evicts_home_pagination_prefix() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, blobs, _theme) = boot(tmp.path());
    let id = seed_post(&store, SLUG, Status::Published).await;

    let home_p2_key = crate::home_page_cache_key(2);
    blobs.put(&home_p2_key, b"cached".to_vec()).await.unwrap();

    let engine = ServeEngine::new(
        Arc::clone(&store),
        Arc::clone(&blobs),
        Arc::new(NoCustomBlocks),
    );
    engine
        .apply_change(&change(ChangeKind::Update, id))
        .await
        .expect("post change applies");

    assert!(
        !blobs.exists(&home_p2_key).await.unwrap(),
        "a post change must evict home pagination — it re-slices every boundary"
    );
}
