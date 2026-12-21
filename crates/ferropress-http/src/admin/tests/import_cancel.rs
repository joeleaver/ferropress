//! Cancelling an import, and the busy answer that names the running one: an import
//! stalled downloading its images is cancelled by another Administrator, stops with
//! what it imported before then kept and reported, and a re-run finishes it.

use std::time::Duration;

use super::import_apply::{SAMPLE, apply, count, sample, site, tally};
use super::import_jobs::{start, upload};
use super::*;
use crate::admin::AuthedUser;
use crate::import::jobs::ImportJobs;
use crate::import::{self, Importer, MediaSource, Options, Stop};
use ferropress_core::{MEDIA_TYPE, TERM_TYPE};
use serde_json::{Value, json};

/// A site whose import jobs stall on their first image until cancelled, and the
/// cookie of an Administrator (jane) signed in to it.
pub(super) async fn stalled_site(
    dir: &Path,
) -> (Arc<dyn RhypeStore>, AppState, AuthedUser, String) {
    let (store, mut state, who) = site(dir).await;
    state.imports = ImportJobs::with_stalled_media();
    let cookie = admin_cookie(&state, &store).await;
    (store, state, who, cookie)
}

async fn job(state: &AppState, cookie: &str, id: &str) -> Value {
    let (status, body) = send(
        state,
        "GET",
        &format!("/admin/api/import/jobs/{id}"),
        cookie,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body["job"].clone()
}

/// Read job `id` until `until` holds of it, letting it run in between.
pub(super) async fn watch(
    state: &AppState,
    cookie: &str,
    id: &str,
    until: impl Fn(&Value) -> bool,
) -> Value {
    for _ in 0..2000 {
        let job = job(state, cookie, id).await;
        if until(&job) {
            return job;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    panic!("job {id} never got there: {}", job(state, cookie, id).await);
}

pub(super) async fn cancel(state: &AppState, cookie: &str, id: &str) -> (StatusCode, Value) {
    send(
        state,
        "POST",
        &format!("/admin/api/import/jobs/{id}/cancel"),
        cookie,
        None,
    )
    .await
}

#[tokio::test]
async fn a_busy_site_names_the_running_import_which_another_administrator_cancels() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state, who, jane) = stalled_site(dir.path()).await;
    seed_user(&store, "second", "hunter2hunter2", "administrator").await;
    let second = login_cookie(&state, "second").await;

    let (_, body) = upload(&state, &jane, SAMPLE).await;
    let upload_id = body["upload"]["id"].as_str().unwrap().to_owned();
    let (status, body) = start(&state, &jane, json!({ "upload_id": upload_id })).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    let id = body["job"]["id"].as_str().unwrap().to_owned();
    // It stalls downloading its first image, the authors and terms written.
    watch(&state, &jane, &id, |j| j["progress"]["step"] == "media").await;

    // Another import meanwhile is refused with the running one: whose, on what, where.
    let (_, body) = upload(&state, &second, SAMPLE).await;
    let theirs = body["upload"]["id"].as_str().unwrap().to_owned();
    let (status, body) = start(
        &state,
        &second,
        json!({ "upload_id": theirs, "dry_run": true }),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    let running = &body["running_job"];
    assert_eq!(running["id"], id.as_str(), "{body}");
    assert_eq!(running["started_by"], "jane");
    assert_eq!(running["status"], "running");
    assert_eq!(running["upload"]["name"], "site.WordPress.xml");
    assert_eq!(running["progress"]["step"], "media");
    let message = body["error"].as_str().unwrap();
    for part in [
        "jane's import of site.WordPress.xml",
        "media step",
        &id,
        "cancel",
    ] {
        assert!(message.contains(part), "{part:?} not in {message:?}");
    }

    // The second Administrator cancels it: the download under way is dropped.
    let (status, body) = cancel(&state, &second, &id).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["job"]["cancelled_by"], "second", "{body}");
    let stopped = watch(&state, &jane, &id, |j| j["status"] != "running").await;
    assert_eq!(stopped["status"], "cancelled", "{stopped}");
    assert_eq!(stopped["cancelled_by"], "second");
    let result = &stopped["result"];
    assert_eq!(result["wrote"], true, "{result}");
    assert_eq!(result["tally"]["author"]["created"], 2, "{result}");
    assert!(result["tally"].get("post").is_none(), "{result}");
    let cancelled: Vec<&Value> = result["findings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| f["code"] == "import_cancelled")
        .collect();
    assert_eq!(cancelled.len(), 1, "{result}");
    let said = cancelled[0]["message"].as_str().unwrap();
    assert!(
        said.contains("second") && said.contains("media step"),
        "{said}"
    );
    // What it did before then stays; nothing after it was touched.
    assert_eq!(count(&store, POST_TYPE).await, 0);
    assert!(count(&store, TERM_TYPE).await > 0);

    // It has ended: cancelling again is a conflict, and the site is free again.
    let (status, _) = cancel(&state, &jane, &id).await;
    assert_eq!(status, StatusCode::CONFLICT);
    let (status, body) = cancel(&state, &jane, "no-such-job").await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");

    // Running the export again finishes it, over what the cancelled run recorded.
    let rest = apply(&state, &who, &sample(), &Options::default()).await;
    assert_eq!(
        tally(&rest, "author").unchanged,
        2,
        "{}",
        rest.render_tally()
    );
    assert_eq!(tally(&rest, "media").created, 2, "{}", rest.render_tally());
    assert_eq!(tally(&rest, "post").created, 5, "{}", rest.render_tally());
    assert_eq!(count(&store, POST_TYPE).await, 5);
}

/// Every file is the tiny PNG, and fetching one asks the import to stop.
struct StopOnFetch(Arc<Stop>);

impl MediaSource for StopOnFetch {
    async fn fetch(&self, _file: &str, _url: &str, _limit: usize) -> Result<Vec<u8>, String> {
        self.0.request("jane");
        Ok(super::media::tiny_png())
    }
}

#[tokio::test]
async fn a_stop_mid_step_keeps_the_object_written_and_reaches_no_further() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state, who) = site(dir.path()).await;
    let stop = Arc::new(Stop::default());
    let importer = Importer::authorize(&who).unwrap();
    let opts = Options {
        stop: Some(Arc::clone(&stop)),
        ..Options::default()
    };
    let o = import::apply(&state, &importer, &sample(), &opts, &StopOnFetch(stop))
        .await
        .unwrap();
    // The image being fetched when the stop came is written, with its record; the
    // second is not reached, nor any later step.
    assert_eq!(o.stopped_in, Some("media"));
    assert_eq!(tally(&o, "media").created, 1, "{}", o.render_tally());
    assert_eq!(count(&store, MEDIA_TYPE).await, 1);
    assert_eq!(count(&store, POST_TYPE).await, 0);
    let rest = apply(&state, &who, &sample(), &Options::default()).await;
    assert_eq!(
        tally(&rest, "media").unchanged,
        1,
        "{}",
        rest.render_tally()
    );
    assert_eq!(tally(&rest, "media").created, 1, "{}", rest.render_tally());
    assert_eq!(count(&store, MEDIA_TYPE).await, 2);
}

/// A stop that comes as the last object of a step is written is reported against the
/// step it left unreached, not the one it let finish.
#[tokio::test]
async fn a_stop_after_a_steps_last_object_names_the_next_step() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state, who) = site(dir.path()).await;
    // The sample with one image: the stop comes as the last one is fetched.
    let start = SAMPLE.find("<title><![CDATA[dog]]>").expect("the dog item");
    let start = SAMPLE[..start].rfind("<item>").unwrap();
    let end = start + SAMPLE[start..].find("</item>").unwrap() + "</item>".len();
    let one_image = format!("{}{}", &SAMPLE[..start], &SAMPLE[end..]);
    let export = ferropress_import::wxr::parse(&one_image).unwrap();
    let stop = Arc::new(Stop::default());
    let importer = Importer::authorize(&who).unwrap();
    let opts = Options {
        stop: Some(Arc::clone(&stop)),
        ..Options::default()
    };
    let o = import::apply(&state, &importer, &export, &opts, &StopOnFetch(stop))
        .await
        .unwrap();
    assert_eq!(o.stopped_in, Some("entries"), "{}", o.render_tally());
    assert_eq!(tally(&o, "media").created, 1, "{}", o.render_tally());
    assert_eq!(count(&store, MEDIA_TYPE).await, 1);
    assert_eq!(count(&store, POST_TYPE).await, 0);
}

#[tokio::test]
async fn a_cancelled_dry_run_says_its_report_is_partial() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state, who) = site(dir.path()).await;
    let stop = Arc::new(Stop::default());
    stop.request("jane");
    let opts = Options {
        dry_run: true,
        stop: Some(stop),
        ..Options::default()
    };
    let o = apply(&state, &who, &sample(), &opts).await;
    assert_eq!(o.stopped_in, Some("authors"));
    assert_eq!(tally(&o, "author"), crate::import::Tally::default());
    let said: Vec<&str> = o
        .report
        .findings
        .iter()
        .filter(|f| f.code == "import_cancelled")
        .map(|f| f.message.as_str())
        .collect();
    assert_eq!(
        said,
        [
            "cancelled by jane during the authors step; its report covers only what it reached before then"
        ]
    );
    assert_eq!(
        count(&store, ferropress_core::USER_TYPE).await,
        1,
        "a dry run writes nothing"
    );
}
