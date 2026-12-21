//! Date archives: `/{yyyy}[/{mm}[/{dd}]]` routing, precedence, paging, the site timezone, the
//! toggle, and their cache eviction.

use super::*;
use crate::{Chrome, WidgetBoard};

/// 2024-03-15T12:00Z, 2024-03-20T12:00Z, 2024-04-02T12:00Z and 2023-12-31T12:00Z.
pub(super) const MAR_15: i64 = 1_710_504_000_000;
pub(super) const MAR_20: i64 = 1_710_936_000_000;
pub(super) const APR_02: i64 = 1_712_059_200_000;
pub(super) const DEC_31_2023: i64 = 1_704_024_000_000;
/// 2024-03-31T23:30Z: still March in UTC, already April 1st in Tokyo (UTC+9).
pub(super) const MAR_31_LATE: i64 = 1_711_927_800_000;

/// The content index as the regen loop keeps it: loaded fresh from the store.
async fn index_of(store: &Arc<dyn RhypeStore>) -> crate::ContentIndex {
    crate::load_content_index(store)
        .await
        .expect("load the content index")
}

/// Serve `path` with `settings` and no taxonomies, through the cache-first read path.
async fn serve(
    store: &Arc<dyn RhypeStore>,
    blobs: &Arc<dyn BlobStore>,
    theme: &ThemeEngine,
    settings: &SiteSettings,
    path: &str,
) -> crate::Resolved {
    let index = index_of(store).await;
    serve_path(
        store,
        &PrerenderCache::new(Arc::clone(blobs)).begin_render(),
        theme,
        &NoCustomBlocks,
        &Chrome {
            now: 0,
            settings,
            authors: &AuthorDirectory::default(),
            menus: &crate::MenuSet::default(),
            index: &index,
            comment_counts: &crate::CommentCounts::default(),
            taxonomies: &crate::TaxonomySet::default(),
            widgets: &WidgetBoard::default(),
            features: crate::Features::default(),
        },
        path,
    )
    .await
}

/// [`serve`], expecting a page.
async fn found(
    store: &Arc<dyn RhypeStore>,
    blobs: &Arc<dyn BlobStore>,
    theme: &ThemeEngine,
    settings: &SiteSettings,
    path: &str,
) -> String {
    match serve(store, blobs, theme, settings, path).await {
        crate::Resolved::Found(html) => html,
        other => panic!("{path}: expected Found, got {other:?}"),
    }
}

/// [`serve`], expecting a 404.
async fn not_found(
    store: &Arc<dyn RhypeStore>,
    blobs: &Arc<dyn BlobStore>,
    theme: &ThemeEngine,
    settings: &SiteSettings,
    path: &str,
) {
    match serve(store, blobs, theme, settings, path).await {
        crate::Resolved::NotFound => {}
        other => panic!("{path}: expected NotFound, got {other:?}"),
    }
}

async fn seed_calendar(store: &Arc<dyn RhypeStore>) {
    seed_feed_post(store, "ides", "Ides Dispatch", "u-1", MAR_15).await;
    seed_feed_post(store, "equinox", "Equinox Dispatch", "u-2", MAR_20).await;
    seed_feed_post(store, "april", "April Dispatch", "u-3", APR_02).await;
    seed_feed_post(store, "new-year", "Eve Dispatch", "u-4", DEC_31_2023).await;
    // A draft dated in March is never listed.
    let draft = seed_titled_post(store, "draft", "Draft Dispatch", Status::Draft).await;
    let mut fields = HashMap::new();
    fields.insert("published_at".to_owned(), Value::DateTime(MAR_15));
    store
        .update(&TypeName::from(POST_TYPE), draft, fields)
        .await
        .unwrap();
}

#[tokio::test]
async fn year_month_and_day_archives_list_the_posts_published_in_them() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, blobs, theme) = boot(tmp.path());
    seed_calendar(&store).await;
    let settings = SiteSettings::defaults();

    let year = found(&store, &blobs, &theme, &settings, "/2024").await;
    for listed in ["Ides Dispatch", "Equinox Dispatch", "April Dispatch"] {
        assert!(year.contains(listed), "2024 lists {listed}");
    }
    assert!(!year.contains("Eve Dispatch"), "2023's post is not in 2024");
    assert!(!year.contains("Draft Dispatch"), "a draft is never listed");
    // Newest first.
    assert!(year.find("April Dispatch") < year.find("Ides Dispatch"));

    let march = found(&store, &blobs, &theme, &settings, "/2024/03/").await;
    assert!(march.contains("March 2024"), "the month heading");
    assert!(march.contains("Ides Dispatch") && march.contains("Equinox Dispatch"));
    assert!(!march.contains("April Dispatch"));
    assert!(
        march.contains(r#"<link rel="canonical" href="&#x2f;2024&#x2f;03">"#),
        "canonical is the slashless period path: {march}"
    );

    let day = found(&store, &blobs, &theme, &settings, "/2024/03/15").await;
    assert!(day.contains("Ides Dispatch") && !day.contains("Equinox Dispatch"));
    assert!(
        day.contains("March 15, 2024"),
        "the day heading uses the site's date format"
    );
}

#[tokio::test]
async fn an_empty_period_a_bad_date_and_a_non_canonical_spelling_are_404s() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, blobs, theme) = boot(tmp.path());
    seed_calendar(&store).await;
    let settings = SiteSettings::defaults();

    for path in [
        "/2022",
        "/2024/05",
        "/2024/03/16",
        "/2024/02/30",
        "/2024/3",
        "/2024/13",
    ] {
        not_found(&store, &blobs, &theme, &settings, path).await;
    }
}

#[tokio::test]
async fn date_archives_page_like_every_listing() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, blobs, theme) = boot(tmp.path());
    seed_calendar(&store).await;
    let mut settings = SiteSettings::defaults();
    settings.posts_per_page = 2;

    let first = found(&store, &blobs, &theme, &settings, "/2024").await;
    assert!(first.contains("April Dispatch") && first.contains("Equinox Dispatch"));
    assert!(
        first.contains(r#"href="&#x2f;2024&#x2f;page&#x2f;2""#),
        "the older-page link"
    );
    let second = found(&store, &blobs, &theme, &settings, "/2024/page/2").await;
    assert!(second.contains("Ides Dispatch") && !second.contains("April Dispatch"));
    not_found(&store, &blobs, &theme, &settings, "/2024/page/3").await;
    // Served again from the cache, with the out-of-range gate armed by page 1.
    let cached = found(&store, &blobs, &theme, &settings, "/2024/page/2").await;
    assert_eq!(cached, second);
    not_found(&store, &blobs, &theme, &settings, "/2024/page/3").await;
}

#[tokio::test]
async fn a_post_or_page_at_a_date_path_wins_over_the_archive() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, blobs, theme) = boot(tmp.path());
    seed_calendar(&store).await;
    let settings = SiteSettings::defaults();
    let mut paged = settings.clone();
    paged.posts_per_page = 1;
    // Page 2 of 2024 is cached before the post that will shadow it is published.
    found(&store, &blobs, &theme, &paged, "/2024/page/2").await;
    seed_titled_post(&store, "2024", "A Post Called 2024", Status::Published).await;

    let html = found(&store, &blobs, &theme, &settings, "/2024").await;
    assert!(html.contains("A Post Called 2024"), "the post keeps /2024");
    assert!(!html.contains("Equinox Dispatch"), "no archive at /2024");
    // The month under it is still a date archive: nothing lives at that exact path.
    let march = found(&store, &blobs, &theme, &settings, "/2024/03").await;
    assert!(march.contains("Equinox Dispatch"));
    // A shadowed archive serves none of its later pages either: not from the cache, and not
    // through the uncached resolver.
    not_found(&store, &blobs, &theme, &paged, "/2024/page/2").await;
    let index = index_of(&store).await;
    let chrome = Chrome {
        now: 0,
        settings: &paged,
        authors: &AuthorDirectory::default(),
        menus: &crate::MenuSet::default(),
        index: &index,
        comment_counts: &crate::CommentCounts::default(),
        taxonomies: &crate::TaxonomySet::default(),
        widgets: &WidgetBoard::default(),
        features: crate::Features::default(),
    };
    assert!(matches!(
        crate::resolve_path(&store, &theme, &NoCustomBlocks, &chrome, "/2024/page/2").await,
        crate::Resolved::NotFound
    ));
    let found_march_2 = found(&store, &blobs, &theme, &paged, "/2024/03/page/2").await;
    assert!(
        found_march_2.contains("Ides Dispatch"),
        "an unshadowed period still pages"
    );
    assert!(
        !crate::is_date_archive(&store, &index_of(&store).await, &paged, "2024/page/2")
            .await
            .unwrap()
    );
}

#[tokio::test]
async fn periods_follow_the_site_timezone() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, blobs, theme) = boot(tmp.path());
    seed_feed_post(&store, "late", "Late Night Dispatch", "u-9", MAR_31_LATE).await;

    let utc = SiteSettings::defaults();
    found(&store, &blobs, &theme, &utc, "/2024/03/31").await;
    not_found(&store, &blobs, &theme, &utc, "/2024/04/01").await;

    // A fresh cache: a timezone change evicts every date archive (see the eviction test).
    let tmp2 = tempfile::tempdir().unwrap();
    let (store2, blobs2, theme2) = boot(tmp2.path());
    seed_feed_post(&store2, "late", "Late Night Dispatch", "u-9", MAR_31_LATE).await;
    let mut tokyo = SiteSettings::defaults();
    tokyo.timezone = "Asia/Tokyo".to_owned();
    found(&store2, &blobs2, &theme2, &tokyo, "/2024/04/01").await;
    not_found(&store2, &blobs2, &theme2, &tokyo, "/2024/03/31").await;
}

#[tokio::test]
async fn turning_date_archives_off_404s_them() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, blobs, theme) = boot(tmp.path());
    seed_calendar(&store).await;
    let mut settings = SiteSettings::defaults();
    found(&store, &blobs, &theme, &settings, "/2024").await;
    settings.date_archives = false;
    // Even with page 1 cached, the toggle is checked before the cache.
    not_found(&store, &blobs, &theme, &settings, "/2024").await;
    not_found(&store, &blobs, &theme, &settings, "/2024/page/2").await;
}

#[tokio::test]
async fn the_uncached_resolver_agrees() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, _blobs, theme) = boot(tmp.path());
    seed_calendar(&store).await;
    let settings = SiteSettings::defaults();
    let index = index_of(&store).await;
    let chrome = Chrome {
        now: 0,
        settings: &settings,
        authors: &AuthorDirectory::default(),
        menus: &crate::MenuSet::default(),
        index: &index,
        comment_counts: &crate::CommentCounts::default(),
        taxonomies: &crate::TaxonomySet::default(),
        widgets: &WidgetBoard::default(),
        features: crate::Features::default(),
    };
    match crate::resolve_path(&store, &theme, &NoCustomBlocks, &chrome, "/2024/03").await {
        crate::Resolved::Found(html) => assert!(html.contains("Equinox Dispatch")),
        other => panic!("expected Found, got {other:?}"),
    }
    assert!(matches!(
        crate::resolve_path(&store, &theme, &NoCustomBlocks, &chrome, "/2024/05").await,
        crate::Resolved::NotFound
    ));
}

#[tokio::test]
async fn is_date_archive_answers_for_live_unshadowed_periods_only() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, _blobs, _theme) = boot(tmp.path());
    seed_calendar(&store).await;
    seed_titled_post(&store, "2023", "A Post Called 2023", Status::Published).await;
    let index = index_of(&store).await;
    let mut settings = SiteSettings::defaults();

    assert!(
        crate::is_date_archive(&store, &index, &settings, "2024/03")
            .await
            .unwrap()
    );
    assert!(
        !crate::is_date_archive(&store, &index, &settings, "2024/05")
            .await
            .unwrap()
    );
    assert!(
        !crate::is_date_archive(&store, &index, &settings, "2023")
            .await
            .unwrap(),
        "content wins"
    );
    assert!(
        !crate::is_date_archive(&store, &index, &settings, "about")
            .await
            .unwrap()
    );
    assert!(
        crate::is_date_archive(&store, &index, &settings, "2024/page/1")
            .await
            .unwrap()
    );
    assert!(
        !crate::is_date_archive(&store, &index, &settings, "2024/page/2")
            .await
            .unwrap(),
        "three posts fill one page"
    );
    settings.date_archives = false;
    assert!(
        !crate::is_date_archive(&store, &index, &settings, "2024")
            .await
            .unwrap()
    );
}

/// An empty period, or a page past a period's last, is answered from the live content index:
/// date paths are open to every crawler and an empty one is never cached, so it must load no
/// posts. A period with posts does read them.
#[tokio::test]
async fn an_empty_period_answers_without_loading_posts() {
    use super::counting_store::CountingStore;
    use std::sync::atomic::{AtomicUsize, Ordering};

    let tmp = tempfile::tempdir().unwrap();
    let (inner, blobs, theme) = boot(tmp.path());
    seed_calendar(&inner).await;
    let index = index_of(&inner).await;
    let counting = Arc::new(CountingStore {
        inner,
        writes: AtomicUsize::new(0),
        scans: AtomicUsize::new(0),
        id_reads: Default::default(),
    });
    let store: Arc<dyn RhypeStore> = counting.clone();
    let settings = SiteSettings::defaults();
    let chrome = Chrome {
        now: 0,
        settings: &settings,
        authors: &AuthorDirectory::default(),
        menus: &crate::MenuSet::default(),
        index: &index,
        comment_counts: &crate::CommentCounts::default(),
        taxonomies: &crate::TaxonomySet::default(),
        widgets: &WidgetBoard::default(),
        features: crate::Features::default(),
    };
    let cache = PrerenderCache::new(Arc::clone(&blobs));
    for path in [
        "/1999",
        "/0001/01/01",
        "/2024/05",
        "/2024/03/16",
        "/2024/page/2",
    ] {
        let resolved = serve_path(
            &store,
            &cache.begin_render(),
            &theme,
            &NoCustomBlocks,
            &chrome,
            path,
        )
        .await;
        assert!(matches!(resolved, crate::Resolved::NotFound), "{path}");
        assert!(
            matches!(
                crate::resolve_path(&store, &theme, &NoCustomBlocks, &chrome, path).await,
                crate::Resolved::NotFound
            ),
            "{path}"
        );
        assert!(
            !crate::is_date_archive(&store, &index, &settings, path.trim_start_matches('/'))
                .await
                .unwrap()
        );
    }
    assert_eq!(
        counting.scans.load(Ordering::SeqCst),
        0,
        "no post was loaded"
    );

    let resolved = serve_path(
        &store,
        &cache.begin_render(),
        &theme,
        &NoCustomBlocks,
        &chrome,
        "/2024/03",
    )
    .await;
    assert!(matches!(resolved, crate::Resolved::Found(_)));
    assert!(
        counting.scans.load(Ordering::SeqCst) > 0,
        "a real period does read"
    );
}

/// Warm `/2024/03`'s cache entry, returning an engine to apply changes with.
async fn warm(
    store: &Arc<dyn RhypeStore>,
    blobs: &Arc<dyn BlobStore>,
    theme: &ThemeEngine,
) -> (ServeEngine, ferropress_core::ports::BlobKey) {
    let key = crate::date_archive_cache_key("2024/03", 1);
    found(store, blobs, theme, &SiteSettings::defaults(), "/2024/03").await;
    assert!(
        blobs.exists(&key).await.unwrap(),
        "the date archive is cached"
    );
    let engine = ServeEngine::new(
        Arc::clone(store),
        Arc::clone(blobs),
        Arc::new(NoCustomBlocks),
    )
    .with_settings(SettingsHandle::new(SiteSettings::defaults()));
    (engine, key)
}

#[tokio::test]
async fn a_post_change_evicts_the_date_archives() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, blobs, theme) = boot(tmp.path());
    seed_calendar(&store).await;
    let later = seed_feed_post(&store, "later", "Later", "u-5", APR_02).await;
    let (engine, key) = warm(&store, &blobs, &theme).await;

    engine
        .apply_change(&change(ChangeKind::Update, later))
        .await
        .unwrap();
    assert!(
        !blobs.exists(&key).await.unwrap(),
        "any post change can move a post into a period"
    );
}

#[tokio::test]
async fn the_settings_that_move_periods_evict_them_and_others_do_not() {
    let tmp = tempfile::tempdir().unwrap();
    let (store, blobs, theme) = boot(tmp.path());
    seed_calendar(&store).await;

    for key in ["site.title", "site.date_format", "reading.feed_items"] {
        let (engine, cached) = warm(&store, &blobs, &theme).await;
        engine
            .apply_change(&setting_change_with_key(ChangeKind::Update, key))
            .await
            .unwrap();
        assert!(blobs.exists(&cached).await.unwrap(), "{key} must not evict");
    }
    for key in [
        "reading.posts_per_page",
        "site.timezone",
        "reading.date_archives",
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let (store, blobs, theme) = boot(tmp.path());
        seed_calendar(&store).await;
        let (engine, cached) = warm(&store, &blobs, &theme).await;
        engine
            .apply_change(&setting_change_with_key(ChangeKind::Update, key))
            .await
            .unwrap();
        assert!(!blobs.exists(&cached).await.unwrap(), "{key} must evict");
    }
}
