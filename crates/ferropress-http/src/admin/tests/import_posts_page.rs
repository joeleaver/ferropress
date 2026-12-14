//! The import's posts page (`posts_page`): the page at that path on the old site made
//! the posts page (`reading.page_for_posts`) through the Settings service, a dry run
//! that only says so, and the findings when there is no such page or it isn't
//! published, with the rest of the import applied. Then the option through the admin
//! Import API.

use std::time::Duration;

use super::import_apply::{SAMPLE, apply, by_field, count, sample, site};
use super::import_jobs::{jobs_site, start, upload};
use super::*;
use crate::admin::AuthedUser;
use crate::admin::settings::service as settings;
use crate::import::jobs::FindingsQuery;
use crate::import::{Options, Outcome};
use ferropress_core::{PAGE_TYPE, POST_TYPE};
use ferropress_import::report::{Finding, Level};
use ferropress_import::wxr::Export;
use serde_json::json;

/// The sample export with one more page, `slug` (WordPress id 70) under `parent` (0 for
/// none; the sample's About page is 11), with WordPress status `status`.
fn with_page(slug: &str, parent: u64, status: &str) -> Export {
    let mut export = sample();
    let about = export
        .items
        .iter()
        .find(|i| i.id == 11)
        .expect("the sample's About page")
        .clone();
    export.items.push(ferropress_import::wxr::Item {
        id: 70,
        title: "Journal".to_owned(),
        link: format!("https://example.com/{slug}/"),
        guid: "https://example.com/?page_id=70".to_owned(),
        slug: slug.to_owned(),
        parent,
        status: status.to_owned(),
        content: "<p>The journal.</p>".to_owned(),
        ..about
    });
    export
}

fn posts_page(path: &str) -> Options {
    Options {
        posts_page: Some(path.to_owned()),
        ..Options::default()
    }
}

/// The stored posts page.
async fn stored(store: &Arc<dyn RhypeStore>) -> Option<u64> {
    let values = ferropress_serve::load_values(store)
        .await
        .expect("settings");
    values
        .get("reading.page_for_posts")
        .and_then(serde_json::Value::as_u64)
}

/// The findings with `code`.
fn findings<'o>(o: &'o Outcome, code: &str) -> Vec<&'o Finding> {
    o.report
        .findings
        .iter()
        .filter(|f| f.code == code)
        .collect()
}

async fn static_homepage(state: &AppState, who: &AuthedUser) {
    let mut values = serde_json::Map::new();
    values.insert("reading.show_on_front".to_owned(), json!("page"));
    settings::put(state, who, &values)
        .await
        .expect("a static homepage");
}

#[tokio::test]
async fn the_page_at_the_path_becomes_the_posts_page() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state, who) = site(dir.path()).await;
    let export = with_page("blog", 0, "publish");

    let out = apply(&state, &who, &export, &posts_page("/blog/")).await;
    let blog = by_field(&store, PAGE_TYPE, "slug", "blog")
        .await
        .expect("the page was imported");
    assert_eq!(stored(&store).await, Some(blog));
    let set = findings(&out, "posts_page_set");
    assert_eq!(set.len(), 1, "{:?}", out.report.findings);
    assert_eq!(set[0].level, Level::Note);
    assert_eq!(set[0].subject.wp_id, Some(70));
    assert!(set[0].message.contains("/blog"), "{}", set[0].message);
    // The homepage shows the latest posts, so the posts page is not in effect yet.
    assert!(set[0].message.contains("static page"), "{}", set[0].message);

    // Again: the same page, set again, and still nothing else changes.
    let again = apply(&state, &who, &export, &posts_page("blog")).await;
    assert!(!again.wrote(), "{}", again.render_tally());
    assert_eq!(findings(&again, "posts_page_set").len(), 1);
    assert_eq!(stored(&store).await, Some(blog));
}

#[tokio::test]
async fn a_nested_page_is_named_by_its_parents_path() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state, who) = site(dir.path()).await;
    static_homepage(&state, &who).await;
    let export = with_page("journal", 11, "publish");

    let out = apply(&state, &who, &export, &posts_page("about/journal")).await;
    let journal = by_field(&store, PAGE_TYPE, "slug", "journal")
        .await
        .expect("the page was imported");
    assert_eq!(stored(&store).await, Some(journal));
    let set = findings(&out, "posts_page_set");
    assert_eq!(set.len(), 1, "{:?}", out.report.findings);
    assert!(
        set[0].message.contains("/about/journal"),
        "{}",
        set[0].message
    );
    // With a static homepage it is in effect: no caveat.
    assert!(
        !set[0].message.contains("static page"),
        "{}",
        set[0].message
    );
}

#[tokio::test]
async fn a_dry_run_reports_the_posts_page_and_sets_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state, who) = site(dir.path()).await;
    let export = with_page("blog", 0, "publish");
    let opts = Options {
        dry_run: true,
        ..posts_page("blog")
    };

    let out = apply(&state, &who, &export, &opts).await;
    assert_eq!(stored(&store).await, None);
    assert_eq!(count(&store, PAGE_TYPE).await, 0);
    let set = findings(&out, "posts_page_set");
    assert_eq!(set.len(), 1, "{:?}", out.report.findings);
    assert!(set[0].message.starts_with("would be"), "{}", set[0].message);

    // A dry run with a path no page has says so too.
    let opts = Options {
        dry_run: true,
        ..posts_page("news")
    };
    let out = apply(&state, &who, &export, &opts).await;
    assert_eq!(findings(&out, "posts_page_not_found").len(), 1);
    assert_eq!(stored(&store).await, None);
}

#[tokio::test]
async fn a_path_no_page_has_is_an_error_and_the_rest_is_imported() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state, who) = site(dir.path()).await;

    // A post's path is not a page's.
    let out = apply(&state, &who, &sample(), &posts_page("night-train-north")).await;
    let missing = findings(&out, "posts_page_not_found");
    assert_eq!(missing.len(), 1, "{:?}", out.report.findings);
    assert_eq!(missing[0].level, Level::Error);
    assert_eq!(missing[0].subject.label, "/night-train-north");
    assert_eq!(stored(&store).await, None);
    assert!(findings(&out, "posts_page_set").is_empty());
    // Everything else went in.
    assert_eq!(count(&store, POST_TYPE).await, 5);
    assert_eq!(count(&store, PAGE_TYPE).await, 1);
    assert!(out.stopped_in.is_none());
}

#[tokio::test]
async fn an_unpublished_page_is_reported_not_set() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state, who) = site(dir.path()).await;
    let export = with_page("blog", 0, "draft");

    let dry = Options {
        dry_run: true,
        ..posts_page("blog")
    };
    let out = apply(&state, &who, &export, &dry).await;
    let refused = findings(&out, "posts_page_not_set");
    assert_eq!(refused.len(), 1, "{:?}", out.report.findings);
    assert!(
        refused[0].message.contains("must be published"),
        "{}",
        refused[0].message
    );

    let out = apply(&state, &who, &export, &posts_page("blog")).await;
    let refused = findings(&out, "posts_page_not_set");
    assert_eq!(refused.len(), 1, "{:?}", out.report.findings);
    assert_eq!(refused[0].level, Level::Error);
    assert_eq!(refused[0].subject.wp_id, Some(70));
    // The Settings service's own refusal.
    assert!(
        refused[0].message.contains("must be published"),
        "{}",
        refused[0].message
    );
    assert_eq!(stored(&store).await, None);
    // The draft itself, and the rest, were imported.
    assert!(by_field(&store, PAGE_TYPE, "slug", "blog").await.is_some());
    assert_eq!(count(&store, POST_TYPE).await, 5);
}

#[tokio::test]
async fn the_posts_page_is_set_through_the_import_api() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state, cookie) = jobs_site(dir.path()).await;
    let (status, body) = upload(&state, &cookie, SAMPLE).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let upload_id = body["upload"]["id"].as_str().unwrap().to_owned();

    // Not a page's path: refused before anything runs.
    let (status, body) = start(
        &state,
        &cookie,
        json!({ "upload_id": upload_id, "posts_page": "/" }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(body["field"], "posts_page", "{body}");

    let (status, body) = start(
        &state,
        &cookie,
        json!({ "upload_id": upload_id, "posts_page": "/about/" }),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    assert_eq!(body["job"]["posts_page"], "about", "{body}");
    let id = body["job"]["id"].as_str().unwrap().to_owned();
    let watcher = crate::import::Importer::authorize(&AuthedUser {
        id: ObjectId(0),
        role: ferropress_core::role::Role::Administrator,
        username: "watcher".to_owned(),
        display_name: String::new(),
        credential: ferropress_core::actor::Credential::Cli,
    })
    .expect("an Administrator");
    let job = state
        .imports
        .get(
            &watcher,
            &id,
            &FindingsQuery::default(),
            Duration::from_secs(60),
        )
        .await
        .expect("the job");
    assert_eq!(job.status, "done");
    let codes: Vec<&str> = job.result.unwrap().codes.iter().map(|c| c.code).collect();
    assert!(codes.contains(&"posts_page_set"), "{codes:?}");
    let about = by_field(&store, PAGE_TYPE, "slug", "about").await;
    assert_eq!(stored(&store).await, about);
}
