//! Widgets on the live site: a widget change, or a change to data a placed widget reads,
//! rebuilds the board through the regen loop's `apply_change`, and the next request on
//! every page (cached or not) shows the new areas. Changes are applied one by one, the way
//! the loop applies them off the feed, so nothing here waits on timing.

use ferropress_core::WIDGET_TYPE;

use super::live_site::LiveSite;
use super::widgets::seed_widget;
use super::*;

/// The marker of the sidebar rail in the built-in theme.
const RAIL: &str = r#"data-fp-area="sidebar""#;

async fn apply(site: &LiveSite, kind: ChangeKind, type_name: &str, id: ObjectId) {
    site.engine
        .apply_change(&change_of(kind, type_name, id.0, 1))
        .await
        .expect("the regen loop applies the change");
}

#[tokio::test]
async fn a_widget_change_reframes_cached_pages() {
    let mut site = LiveSite::new();
    seed_titled_post(&site.store, "alpha", "Alpha Dispatch", Status::Published).await;
    site.load().await;
    let before = site.html("/alpha").await;
    assert!(!before.contains(RAIL), "no widgets, no rail");
    assert!(
        site.blobs
            .exists(&cache_key("/alpha"))
            .await
            .expect("blob check"),
        "the page is cached before the widget change"
    );

    let id = seed_widget(
        &site.store,
        "sidebar",
        0,
        "text",
        "Notice Board",
        serde_json::json!({"content": "Fresh ink"}),
    )
    .await;
    apply(&site, ChangeKind::Create, WIDGET_TYPE, id).await;
    for path in ["/alpha", "/"] {
        let html = site.html(path).await;
        assert!(
            html.contains(RAIL) && html.contains("Notice Board") && html.contains("Fresh ink"),
            "{path} shows the new widget"
        );
    }

    site.update(
        WIDGET_TYPE,
        id,
        vec![("title", Value::String("Bulletin".to_owned()))],
    )
    .await;
    apply(&site, ChangeKind::Update, WIDGET_TYPE, id).await;
    let edited = site.html("/alpha").await;
    assert!(edited.contains("Bulletin") && !edited.contains("Notice Board"));

    site.update(
        WIDGET_TYPE,
        id,
        vec![("area", Value::String(crate::INACTIVE_AREA.to_owned()))],
    )
    .await;
    apply(&site, ChangeKind::Update, WIDGET_TYPE, id).await;
    let parked = site.html("/alpha").await;
    assert!(
        !parked.contains(RAIL) && !parked.contains("Bulletin"),
        "a parked widget leaves the page"
    );
}

#[tokio::test]
async fn publishing_a_post_refreshes_a_recent_posts_widget() {
    let mut site = LiveSite::new();
    seed_titled_post(&site.store, "alpha", "Alpha Dispatch", Status::Published).await;
    seed_widget(
        &site.store,
        "sidebar",
        0,
        "recent_posts",
        "Recent",
        serde_json::json!({}),
    )
    .await;
    site.load().await;
    assert!(!site.html("/alpha").await.contains("Beta Bulletin"));

    let beta = seed_titled_post(&site.store, "beta", "Beta Bulletin", Status::Published).await;
    apply(&site, ChangeKind::Create, POST_TYPE, beta).await;
    let html = site.html("/alpha").await;
    let rail = html.split(RAIL).nth(1).expect("the rail renders");
    assert!(
        rail.contains(r#"href="/beta""#) && rail.contains("Beta Bulletin"),
        "the cached page's rail lists the new post"
    );
}

#[tokio::test]
async fn a_change_no_widget_reads_keeps_the_board() {
    let mut site = LiveSite::new();
    seed_widget(
        &site.store,
        "sidebar",
        0,
        "text",
        "",
        serde_json::json!({"content": "x"}),
    )
    .await;
    site.load().await;
    let before = site.widgets.current();

    let post = seed_titled_post(&site.store, "alpha", "Alpha Dispatch", Status::Published).await;
    apply(&site, ChangeKind::Create, POST_TYPE, post).await;
    let media = seed_media(&site.store, "0192abcd-0000-7000-8000-0000000000bb").await;
    apply(&site, ChangeKind::Create, "Media", media).await;
    assert!(
        Arc::ptr_eq(&before, &site.widgets.current()),
        "a text widget reads no posts or media, so the board is not rebuilt"
    );
}
