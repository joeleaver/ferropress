//! Scheduled publishing on a live site: a post scheduled through the admin API stays off
//! the permalink, the front page and the feed until its time, then goes live on all of
//! them with no further action — the scheduler fires, the regen loop does the rest.
//! Time is a [`ManualTime`]; the schedule is fired by hand, never slept through.

use ferropress_core::value::now_millis;
use ferropress_serve::scheduled::ManualScheduler;
use ferropress_serve::{Clock, ManualTime, ScheduledPublisher, wallclock};

use super::live_site::{boot_live, listed_posts};
use super::*;

const HOUR: i64 = 3_600_000;

fn post(title: &str, slug: &str, extra: serde_json::Value) -> serde_json::Value {
    let mut body = serde_json::json!({
        "title": title,
        "slug": slug,
        "status": "published",
        "block_tree": BlockTree::from_blocks(Vec::new()).to_json_value().expect("empty tree"),
    });
    if let (Some(dst), Some(src)) = (body.as_object_mut(), extra.as_object()) {
        for (k, v) in src {
            dst.insert(k.clone(), v.clone());
        }
    }
    body
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_scheduled_post_is_hidden_until_its_time_then_live_everywhere() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let mut site = boot_live(tmp.path()).await;
    let t0 = now_millis();
    let time = ManualTime::at(t0);
    let scheduler = ManualScheduler::new();
    let publisher = ScheduledPublisher::new(
        Arc::clone(&site.store),
        Arc::new(scheduler.clone()),
        Clock::manual(&time),
    );
    site.state = site.state.clone().with_scheduled_publisher(publisher);
    let cookie = site.admin_session("editor").await;

    // Scheduled an hour out (the site zone is UTC by default), then a post published now.
    let at = wallclock::format_local(t0 + HOUR, "UTC");
    let (code, resp) = site
        .admin(
            "POST",
            "/admin/api/posts",
            &cookie,
            post("Later", "later", serde_json::json!({ "publish_date": at })),
        )
        .await;
    assert_eq!(code, StatusCode::OK, "{resp}");
    assert_eq!(resp["status"], "scheduled");
    let (code, resp) = site
        .admin(
            "POST",
            "/admin/api/posts",
            &cookie,
            post("Now", "now", serde_json::json!({})),
        )
        .await;
    assert_eq!(code, StatusCode::OK, "{resp}");

    // Once the later write is served, the earlier one has been seen too: Later is
    // nowhere public.
    let front = site
        .visit_until("/", "the published post", |s, b| {
            s == StatusCode::OK && b.contains("Now")
        })
        .await;
    assert_eq!(
        listed_posts(&front),
        vec![("/now".to_owned(), "Now".to_owned())]
    );
    let (_, _, feed) = site.visit("/feed.xml").await;
    assert!(
        feed.contains("/now<") && !feed.contains("/later<"),
        "{feed}"
    );
    let (code, _, _) = site.visit("/later").await;
    assert_eq!(code, StatusCode::NOT_FOUND);

    // Its time comes: the schedule fires and the site follows on its own.
    time.set(t0 + HOUR);
    assert_eq!(scheduler.run_due(t0 + HOUR).await, 1);
    site.visit_until("/later", "the scheduled post", |s, _| s == StatusCode::OK)
        .await;
    let front = site
        .visit_until("/", "both posts", |s, b| {
            s == StatusCode::OK && listed_posts(b).len() == 2
        })
        .await;
    assert_eq!(
        listed_posts(&front),
        vec![
            ("/later".to_owned(), "Later".to_owned()),
            ("/now".to_owned(), "Now".to_owned()),
        ],
        "dated an hour after Now, Later leads"
    );
    site.visit_until("/feed.xml", "Later in the feed", |s, b| {
        s == StatusCode::OK && b.contains("/later<")
    })
    .await;
}
