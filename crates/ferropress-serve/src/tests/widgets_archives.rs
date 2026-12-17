//! The Archives widget: the months that have published posts, in the site timezone, each
//! linking to its date archive; what it leaves out; and its refresh through the regen loop
//! when a post is published, unpublished, trashed or redated, or a setting moves the months.

use super::date_archives::{APR_02, DEC_31_2023, MAR_15, MAR_20, MAR_31_LATE};
use super::live_site::LiveSite;
use super::widgets::seed_widget;
use super::*;
use crate::widgets::load_widget_board;

/// The Archives widget's body in the sidebar, or `None` when it renders nothing.
async fn archives(store: &Arc<dyn RhypeStore>) -> Option<String> {
    let board = load_widget_board(store).await.expect("board loads");
    board
        .areas()
        .get("sidebar")
        .and_then(|ws| ws.iter().find(|w| w.kind == "archives"))
        .map(|w| w.html.clone())
}

/// A published post dated `at`.
async fn dated(store: &Arc<dyn RhypeStore>, slug: &str, at: i64) -> ObjectId {
    seed_feed_post(store, slug, slug, &format!("u-{slug}"), at).await
}

fn item(href: &str, name: &str, count: Option<usize>) -> String {
    let count = count
        .map(|n| format!(r#" <span class="fp-widget-count">({n})</span>"#))
        .unwrap_or_default();
    format!(r#"<li><a href="{href}">{name}</a>{count}</li>"#)
}

#[tokio::test]
async fn lists_months_with_published_posts_newest_first_with_counts() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, _blobs, _theme) = boot(tmp.path());
    dated(&store, "ides", MAR_15).await;
    dated(&store, "equinox", MAR_20).await;
    dated(&store, "april", APR_02).await;
    dated(&store, "eve", DEC_31_2023).await;
    let draft = seed_titled_post(&store, "draft", "Draft", Status::Draft).await;
    let mut fields = HashMap::new();
    fields.insert(
        "published_at".to_owned(),
        Value::DateTime(MAR_15 - 86_400_000 * 60),
    );
    store
        .update(&TypeName::from(POST_TYPE), draft, fields)
        .await
        .expect("date the draft");
    seed_widget(
        &store,
        "sidebar",
        0,
        "archives",
        "Archives",
        serde_json::json!({"show_counts": true}),
    )
    .await;

    let html = archives(&store).await.expect("the widget renders");
    let expected = [
        item("/2024/04", "April 2024", Some(1)),
        item("/2024/03", "March 2024", Some(2)),
        item("/2023/12", "December 2023", Some(1)),
    ]
    .concat();
    assert_eq!(
        html,
        format!(r#"<ul class="fp-widget-list" data-fp-widget="archives">{expected}</ul>"#),
        "newest first, published posts only (the draft's January is absent)"
    );
}

#[tokio::test]
async fn counts_are_optional() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, _blobs, _theme) = boot(tmp.path());
    dated(&store, "ides", MAR_15).await;
    seed_widget(&store, "sidebar", 0, "archives", "", serde_json::json!({})).await;
    let html = archives(&store).await.expect("the widget renders");
    assert!(
        html.contains(&item("/2024/03", "March 2024", None)),
        "no count by default: {html}"
    );
}

#[tokio::test]
async fn months_follow_the_site_timezone() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, _blobs, _theme) = boot(tmp.path());
    // 23:30 UTC on March 31st is April 1st in Tokyo.
    dated(&store, "late", MAR_31_LATE).await;
    seed_widget(&store, "sidebar", 0, "archives", "", serde_json::json!({})).await;
    let utc = archives(&store).await.expect("renders");
    assert!(utc.contains(r#"href="/2024/03""#), "{utc}");

    seed_setting(&store, "site.timezone", "\"Asia/Tokyo\"").await;
    let tokyo = archives(&store).await.expect("renders");
    assert!(
        tokyo.contains(r#"href="/2024/04">April 2024<"#) && !tokyo.contains("March"),
        "{tokyo}"
    );
}

#[tokio::test]
async fn nothing_shows_with_date_archives_off_or_no_posts() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, _blobs, _theme) = boot(tmp.path());
    seed_widget(&store, "sidebar", 0, "archives", "", serde_json::json!({})).await;
    assert_eq!(archives(&store).await, None, "no posts, no months");

    dated(&store, "ides", MAR_15).await;
    assert!(archives(&store).await.is_some());
    seed_setting(&store, "reading.date_archives", "false").await;
    assert_eq!(
        archives(&store).await,
        None,
        "with date archives off there is nothing to link to"
    );
}

#[tokio::test]
async fn a_month_whose_address_is_a_page_is_left_out() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, _blobs, _theme) = boot(tmp.path());
    dated(&store, "ides", MAR_15).await;
    dated(&store, "april", APR_02).await;
    let page = seed_page(&store, "03", Status::Published, "A page at a month's path").await;
    let path = HashMap::from([("path".to_owned(), Value::String("2024/03".to_owned()))]);
    store
        .update(&TypeName::from(PAGE_TYPE), page, path)
        .await
        .expect("set the page path");
    seed_widget(&store, "sidebar", 0, "archives", "", serde_json::json!({})).await;

    let html = archives(&store).await.expect("renders");
    assert!(
        html.contains(r#"href="/2024/04""#) && !html.contains(r#"href="/2024/03""#),
        "the page wins at /2024/03, so its archive is never served there: {html}"
    );
}

/// A month in the sidebar of a cached page, as the regen loop keeps it.
async fn rail_months(site: &LiveSite) -> String {
    let html = site.html("/anchor").await;
    let start = html
        .find(r#"data-fp-widget="archives""#)
        .unwrap_or(html.len());
    let rest = &html[start..];
    rest[..rest.find("</ul>").unwrap_or(rest.len())].to_owned()
}

async fn apply(site: &LiveSite, kind: ChangeKind, type_name: &str, id: ObjectId) {
    site.engine
        .apply_change(&change_of(kind, type_name, id.0, 1))
        .await
        .expect("the regen loop applies the change");
}

#[tokio::test]
async fn the_widget_follows_publishing_unpublishing_trashing_and_redating() {
    let mut site = LiveSite::new();
    // A post every page of the test is served at, in a month of its own.
    dated(&site.store, "anchor", DEC_31_2023).await;
    seed_widget(
        &site.store,
        "sidebar",
        0,
        "archives",
        "Archives",
        serde_json::json!({}),
    )
    .await;
    site.load().await;
    assert!(!rail_months(&site).await.contains("/2024/03"));

    // Published.
    let ides = dated(&site.store, "ides", MAR_15).await;
    apply(&site, ChangeKind::Create, POST_TYPE, ides).await;
    assert!(rail_months(&site).await.contains(r#"href="/2024/03""#));

    // Redated into April: March goes, April comes.
    site.update(
        POST_TYPE,
        ides,
        vec![("published_at", Value::DateTime(APR_02))],
    )
    .await;
    apply(&site, ChangeKind::Update, POST_TYPE, ides).await;
    let months = rail_months(&site).await;
    assert!(
        months.contains(r#"href="/2024/04""#) && !months.contains("/2024/03"),
        "{months}"
    );

    // Unpublished.
    let draft = Value::String(Status::Draft.as_str().to_owned());
    site.update(POST_TYPE, ides, vec![("status", draft)]).await;
    apply(&site, ChangeKind::Update, POST_TYPE, ides).await;
    assert!(!rail_months(&site).await.contains("/2024/04"));

    // Published again, then trashed.
    let published = Value::String(Status::Published.as_str().to_owned());
    site.update(POST_TYPE, ides, vec![("status", published)])
        .await;
    apply(&site, ChangeKind::Update, POST_TYPE, ides).await;
    assert!(rail_months(&site).await.contains("/2024/04"));
    let trashed = Value::String(Status::Trashed.as_str().to_owned());
    site.update(POST_TYPE, ides, vec![("status", trashed)])
        .await;
    apply(&site, ChangeKind::Update, POST_TYPE, ides).await;
    let months = rail_months(&site).await;
    assert!(
        !months.contains("/2024/04") && months.contains("/2023/12"),
        "{months}"
    );
}

#[tokio::test]
async fn turning_date_archives_off_takes_the_widget_away() {
    let mut site = LiveSite::new();
    dated(&site.store, "anchor", DEC_31_2023).await;
    seed_widget(
        &site.store,
        "sidebar",
        0,
        "archives",
        "",
        serde_json::json!({}),
    )
    .await;
    site.load().await;
    assert!(rail_months(&site).await.contains("/2023/12"));

    let id = seed_setting(&site.store, "reading.date_archives", "false").await;
    site.engine
        .apply_change(&Change {
            object_id: id,
            ..setting_change_with_key(ChangeKind::Create, "reading.date_archives")
        })
        .await
        .expect("applies");
    assert!(
        !site
            .html("/anchor")
            .await
            .contains(r#"data-fp-widget="archives""#),
        "nothing to link to, so the widget is left out"
    );
}
