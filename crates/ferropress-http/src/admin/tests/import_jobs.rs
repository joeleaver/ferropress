//! The admin Import API: an export uploaded, run as jobs (a dry run, the import, a
//! re-run) and watched; only Administrators may start and see them; one import at a
//! time.

use std::time::Duration;

use super::import_apply::{SAMPLE, count, site};
use super::*;
use crate::import::jobs::{FindingsQuery, ImportJobs};
use serde_json::json;

/// A site whose import jobs take every image as the tiny PNG, and the cookie of an
/// Administrator signed in to it.
pub(super) async fn jobs_site(dir: &Path) -> (Arc<dyn RhypeStore>, AppState, String) {
    let (store, mut state, _) = site(dir).await;
    state.imports = ImportJobs::with_media(super::media::tiny_png());
    let cookie = admin_cookie(&state, &store).await;
    (store, state, cookie)
}

pub(super) async fn upload(
    state: &AppState,
    cookie: &str,
    body: &str,
) -> (StatusCode, serde_json::Value) {
    let resp = router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/admin/api/import/uploads?name=site.WordPress.xml")
                .header(header::COOKIE, cookie)
                .header(header::CONTENT_TYPE, "application/xml")
                .body(Body::from(body.to_owned()))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = resp.status();
    (status, to_json(resp).await)
}

pub(super) async fn start(
    state: &AppState,
    cookie: &str,
    body: serde_json::Value,
) -> (StatusCode, serde_json::Value) {
    send(state, "POST", "/admin/api/import/jobs", cookie, Some(body)).await
}

/// Wait for job `id` to finish (through the jobs, as MCP does), then read it over HTTP.
pub(super) async fn finished(
    state: &AppState,
    cookie: &str,
    id: &str,
    query: &str,
) -> serde_json::Value {
    // Every Administrator sees every job.
    let watcher = crate::admin::AuthedUser {
        id: ferropress_core::value::ObjectId(0),
        role: ferropress_core::role::Role::Administrator,
        username: "watcher".to_owned(),
        display_name: String::new(),
        credential: ferropress_core::actor::Credential::Cli,
    };
    let watcher = crate::import::Importer::authorize(&watcher).expect("an Administrator");
    state
        .imports
        .get(
            &watcher,
            id,
            &FindingsQuery::default(),
            Duration::from_secs(60),
        )
        .await
        .expect("the job");
    let (status, body) = send(
        state,
        "GET",
        &format!("/admin/api/import/jobs/{id}{query}"),
        cookie,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["job"]["status"], "done", "{body}");
    body["job"].clone()
}

#[tokio::test]
async fn an_export_is_dry_run_imported_and_rerun_through_the_api() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state, cookie) = jobs_site(dir.path()).await;

    let (status, body) = upload(&state, &cookie, SAMPLE).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let up = &body["upload"];
    assert_eq!(up["name"], "site.WordPress.xml");
    assert_eq!(up["counts"]["posts"], 5, "{up}");
    assert_eq!(up["counts"]["pages"], 1, "{up}");
    assert_eq!(up["counts"]["media"], 2, "{up}");
    let upload_id = up["id"].as_str().unwrap().to_owned();

    let (status, body) = start(
        &state,
        &cookie,
        json!({ "upload_id": upload_id, "dry_run": true }),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    assert_eq!(body["job"]["status"], "running");
    let dry = finished(&state, &cookie, body["job"]["id"].as_str().unwrap(), "").await;
    assert_eq!(dry["dry_run"], true);
    assert_eq!(dry["result"]["wrote"], false);
    assert_eq!(dry["result"]["tally"]["post"]["created"], 5, "{dry}");
    assert_eq!(
        count(&store, POST_TYPE).await,
        0,
        "a dry run writes nothing"
    );

    let (_, body) = start(&state, &cookie, json!({ "upload_id": upload_id })).await;
    let id = body["job"]["id"].as_str().unwrap().to_owned();
    let done = finished(&state, &cookie, &id, "?limit=2&level=warning").await;
    let result = &done["result"];
    assert_eq!(result["wrote"], true);
    assert_eq!(result["tally"]["post"]["created"], 5, "{result}");
    assert_eq!(result["tally"]["media"]["created"], 2, "{result}");
    assert_eq!(done["progress"]["step"], "redirects", "{done}");
    assert_eq!(count(&store, POST_TYPE).await, 5);
    // A page of the warnings: two of them, and how many there are.
    let page = result["findings"].as_array().unwrap();
    assert!(page.len() <= 2);
    assert!(page.iter().all(|f| f["level"] == "warning"), "{page:?}");
    assert_eq!(result["findings_total"], result["warnings"]);
    assert!(
        result["codes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["count"].as_u64() > Some(0))
    );

    let (_, body) = start(&state, &cookie, json!({ "upload_id": upload_id })).await;
    let again = finished(&state, &cookie, body["job"]["id"].as_str().unwrap(), "").await;
    assert_eq!(again["result"]["wrote"], false, "{again}");
    assert_eq!(again["result"]["tally"]["post"]["unchanged"], 5);

    let (status, body) = send(&state, "GET", "/admin/api/import/jobs", &cookie, None).await;
    assert_eq!(status, StatusCode::OK);
    let jobs = body["jobs"].as_array().unwrap();
    assert_eq!(jobs.len(), 3);
    assert!(
        jobs.iter().all(|j| j["result"]["findings"]
            .as_array()
            .is_some_and(Vec::is_empty)),
        "the list carries no findings"
    );
}

#[tokio::test]
async fn what_is_not_an_export_is_refused_at_upload() {
    let dir = tempfile::tempdir().unwrap();
    let (_, state, cookie) = jobs_site(dir.path()).await;
    let (status, body) = upload(&state, &cookie, "<html><body>hi</body></html>").await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    let (status, _) = upload(&state, &cookie, "not xml at all <").await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn one_import_runs_at_a_time() {
    let dir = tempfile::tempdir().unwrap();
    let (_, state, cookie) = jobs_site(dir.path()).await;
    let (_, body) = upload(&state, &cookie, SAMPLE).await;
    let upload_id = body["upload"]["id"].as_str().unwrap().to_owned();
    // The test runtime runs one task at a time: the first job has not run yet.
    let (first, body) = start(&state, &cookie, json!({ "upload_id": upload_id })).await;
    assert_eq!(first, StatusCode::ACCEPTED);
    let id = body["job"]["id"].as_str().unwrap().to_owned();
    let (second, body) = start(&state, &cookie, json!({ "upload_id": upload_id })).await;
    assert_eq!(second, StatusCode::CONFLICT, "{body}");
    finished(&state, &cookie, &id, "").await;
    let (third, _) = start(
        &state,
        &cookie,
        json!({ "upload_id": upload_id, "dry_run": true }),
    )
    .await;
    assert_eq!(third, StatusCode::ACCEPTED);
}

#[tokio::test]
async fn only_administrators_may_import_over_the_api() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state, admin) = jobs_site(dir.path()).await;
    // An upload and a job of the Administrator's, which the others try to reach.
    let (_, body) = upload(&state, &admin, SAMPLE).await;
    let theirs = body["upload"]["id"].as_str().unwrap().to_owned();
    let (_, body) = start(
        &state,
        &admin,
        json!({ "upload_id": theirs, "dry_run": true }),
    )
    .await;
    let id = body["job"]["id"].as_str().unwrap().to_owned();
    finished(&state, &admin, &id, "").await;

    for role in ["editor", "author", "contributor"] {
        seed_user(&store, role, "hunter2hunter2", role).await;
        let cookie = login_cookie(&state, role).await;
        let refused = |(status, body): (StatusCode, serde_json::Value)| {
            assert_eq!(status, StatusCode::FORBIDDEN, "{role}: {body}");
            assert_eq!(
                body["error"],
                crate::import::ONLY_ADMINISTRATORS,
                "{role}: {body}"
            );
        };
        refused(upload(&state, &cookie, SAMPLE).await);
        refused(start(&state, &cookie, json!({ "upload_id": theirs })).await);
        refused(send(&state, "GET", "/admin/api/import/jobs", &cookie, None).await);
        refused(
            send(
                &state,
                "GET",
                &format!("/admin/api/import/jobs/{id}"),
                &cookie,
                None,
            )
            .await,
        );
    }
    assert_eq!(count(&store, POST_TYPE).await, 0, "nothing was imported");
}

#[tokio::test]
async fn uploads_are_their_owners_and_jobs_every_administrators() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state, admin) = jobs_site(dir.path()).await;
    seed_user(&store, "second", "hunter2hunter2", "administrator").await;
    let second = login_cookie(&state, "second").await;

    let (_, body) = upload(&state, &admin, SAMPLE).await;
    let theirs = body["upload"]["id"].as_str().unwrap().to_owned();
    let (status, _) = start(&state, &second, json!({ "upload_id": theirs })).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "another user's upload");
    let (status, body) = start(&state, &admin, json!({ "upload_id": theirs })).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    let id = body["job"]["id"].as_str().unwrap().to_owned();
    finished(&state, &admin, &id, "").await;
    assert_eq!(count(&store, POST_TYPE).await, 5);

    // Every Administrator sees every import.
    let (status, body) = send(&state, "GET", "/admin/api/import/jobs", &second, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["jobs"].as_array().unwrap().len(), 1, "{body}");
    let job = finished(&state, &second, &id, "").await;
    assert_eq!(job["started_by"], "jane", "{job}");

    // An unknown role for new authors is refused, naming the field.
    let (status, body) = start(
        &state,
        &admin,
        json!({ "upload_id": theirs, "author_role": "owner" }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["field"], "author_role", "{body}");
}

#[tokio::test]
async fn a_job_asked_to_reconvert_converts_every_unchanged_entry_again() {
    let dir = tempfile::tempdir().unwrap();
    let (_store, state, cookie) = jobs_site(dir.path()).await;
    let (_, body) = upload(&state, &cookie, SAMPLE).await;
    let upload_id = body["upload"]["id"].as_str().unwrap().to_owned();
    let (_, body) = start(&state, &cookie, json!({ "upload_id": upload_id })).await;
    finished(&state, &cookie, body["job"]["id"].as_str().unwrap(), "").await;

    let (status, body) = start(
        &state,
        &cookie,
        json!({ "upload_id": upload_id, "reconvert": true }),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    assert_eq!(body["job"]["reconvert"], true);
    let job = finished(&state, &cookie, body["job"]["id"].as_str().unwrap(), "").await;
    assert_eq!(job["reconvert"], true);
    assert_eq!(job["result"]["wrote"], true, "{job}");
    let codes = job["result"]["codes"].as_array().unwrap();
    let reconverted = codes
        .iter()
        .find(|c| c["code"] == "reconverted")
        .unwrap_or_else(|| panic!("{job}"));
    assert_eq!(reconverted["level"], "note");
    let tally = &job["result"]["tally"];
    let updated =
        tally["post"]["updated"].as_u64().unwrap() + tally["page"]["updated"].as_u64().unwrap();
    assert_eq!(reconverted["count"].as_u64(), Some(updated), "{job}");
}
