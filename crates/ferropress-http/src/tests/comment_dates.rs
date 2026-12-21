//! A comment's date on a live site: the comments API sends it as the site shows dates, in the
//! site's timezone and date format, following both settings; the feeds keep their own
//! machine-readable form of the same moment.

use super::live_site::{LiveSite, boot_live_over};
use super::*;
use ferropress_core::COMMENT_TYPE;
use ferropress_core::value::rfc3339_to_millis;

/// 9:51 pm on April 16 in New York; already April 17 in UTC.
const LATE_EVENING: &str = "2018-04-17T01:51:00Z";

/// Save `values`, then list the post's one comment until its date reads `expected`.
async fn date_becomes(site: &LiveSite, cookie: &str, values: serde_json::Value, expected: &str) {
    let (code, body) = site
        .admin(
            "PUT",
            "/admin/api/settings",
            cookie,
            serde_json::json!({ "values": values }),
        )
        .await;
    assert_eq!(code, StatusCode::OK, "settings: {body}");
    let listed = site
        .visit_until("/api/comments?slug=late", expected, |_, body| {
            body.contains(&format!("\"date\":\"{expected}\""))
        })
        .await;
    let listed: serde_json::Value = serde_json::from_str(&listed).expect("JSON");
    assert_eq!(
        listed[0]["created_at"], LATE_EVENING,
        "the timestamp an older island bundle reads stays as it was"
    );
    // The post was published at the same moment: its dateline says the same.
    let (_, _, page) = site.visit("/late").await;
    let page = super::live_site::unescape_html(&page);
    assert!(page.contains(&format!("<b>{expected}</b>")), "{page}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_comments_date_follows_the_sites_timezone_and_format() {
    let tmp = tempfile::tempdir().unwrap();
    let store: Arc<dyn RhypeStore> =
        Arc::new(EmbeddedStore::open_in_memory().expect("open in-memory store"));
    let at = Value::DateTime(rfc3339_to_millis(LATE_EVENING).expect("RFC 3339"));
    let post = seed_post(&store, "late", Status::Published).await;
    let mut published: HashMap<String, Value> = HashMap::new();
    published.insert("published_at".to_owned(), at.clone());
    store
        .update(&TypeName::from(POST_TYPE), post, published)
        .await
        .expect("date the post");
    let mut comment: HashMap<String, Value> = HashMap::new();
    for (field, value) in [
        ("status", "approved"),
        ("body", "Still up."),
        ("author_name", "Grace"),
    ] {
        comment.insert(field.to_owned(), Value::String(value.to_owned()));
    }
    comment.insert("created_at".to_owned(), at);
    comment.insert("post".to_owned(), Value::U64(post.0));
    store
        .create(&TypeName::from(COMMENT_TYPE), comment)
        .await
        .expect("seed the comment");
    let site = boot_live_over(tmp.path(), store).await;
    let cookie = site.admin_session("ann").await;

    for (values, expected) in [
        (
            serde_json::json!({ "site.timezone": "America/New_York" }),
            "April 16, 2018",
        ),
        (
            serde_json::json!({ "site.date_format": "d/m/Y" }),
            "16/04/2018",
        ),
        (serde_json::json!({ "site.timezone": "UTC" }), "17/04/2018"),
    ] {
        date_becomes(&site, &cookie, values, expected).await;
        for (feed, stamp) in [
            ("/late/feed", "Tue, 17 Apr 2018 01:51:00 +0000"),
            ("/late/feed/atom", LATE_EVENING),
        ] {
            let (_, _, body) = site.visit(feed).await;
            assert!(body.contains(stamp), "{feed}: {body}");
        }
    }
}
