//! An uploads archive beside the export: sent in parts, read by an import whose site is
//! gone, kept while it may be needed and dropped when it isn't.

use std::io::Write;

use super::import_apply::{SAMPLE, count, site};
use super::import_cancel::{cancel, watch};
use super::import_jobs::{finished, start, upload};
use super::media::tiny_png;
use super::*;
use crate::import::jobs::ImportJobs;
use ferropress_core::MEDIA_TYPE;
use serde_json::{Value, json};

const ARCHIVES: &str = "/admin/api/import/archives";

/// A site importing from one that is gone, its archives kept in `dir/blobs`.
async fn dead_site(dir: &Path) -> (Arc<dyn RhypeStore>, AppState, String) {
    let (store, mut state, _) = site(dir).await;
    state.imports = ImportJobs::with_dead_site(dir.join("spool"));
    let cookie = admin_cookie(&state, &store).await;
    (store, state, cookie)
}

/// A zip of `files` under `uploads/`, each the tiny PNG.
pub(crate) fn uploads_zip(files: &[&str]) -> Vec<u8> {
    let mut zip = zip::write::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for file in files {
        zip.start_file(
            format!("uploads/{file}"),
            zip::write::SimpleFileOptions::default(),
        )
        .unwrap();
        zip.write_all(&tiny_png()).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

/// The files of the sample's two images.
pub(crate) const BOTH: [&str; 2] = ["2024/03/cat-scaled.jpg", "2024/03/dog.png"];

async fn begin(state: &AppState, cookie: &str, size: usize) -> String {
    let body = json!({ "name": "C:\\backup\\uploads.zip", "size": size });
    let (status, body) = send(state, "POST", ARCHIVES, cookie, Some(body)).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert_eq!(body["archive"]["name"], "uploads.zip");
    assert_eq!(body["archive"]["received"], 0);
    assert_eq!(body["archive"]["ready"], false);
    body["archive"]["id"].as_str().unwrap().to_owned()
}

async fn part(
    state: &AppState,
    cookie: &str,
    id: &str,
    offset: usize,
    bytes: &[u8],
) -> (StatusCode, Value) {
    let resp = router(state.clone())
        .oneshot(
            Request::builder()
                .method("PUT")
                .uri(format!("{ARCHIVES}/{id}?offset={offset}"))
                .header(header::COOKIE, cookie)
                .header(header::CONTENT_TYPE, "application/octet-stream")
                .body(Body::from(bytes.to_vec()))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = resp.status();
    if status == StatusCode::PAYLOAD_TOO_LARGE {
        return (status, Value::Null);
    }
    (status, to_json(resp).await)
}

/// Send all of `zip`; returns its id.
async fn sent(state: &AppState, cookie: &str, zip: &[u8]) -> String {
    let id = begin(state, cookie, zip.len()).await;
    let (status, body) = part(state, cookie, &id, 0, zip).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["archive"]["ready"], true, "{body}");
    id
}

/// Run the sample with archive `id` and `options`; the ended job.
async fn run(state: &AppState, cookie: &str, id: &str, options: Value) -> Value {
    let (_, body) = upload(state, cookie, SAMPLE).await;
    let mut body = json!({ "upload_id": body["upload"]["id"], "uploads_archive_id": id });
    body.as_object_mut()
        .unwrap()
        .extend(options.as_object().unwrap().clone());
    let (status, body) = start(state, cookie, body).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    assert_eq!(body["job"]["uploads_archive"]["name"], "uploads.zip");
    let id = body["job"]["id"].as_str().unwrap();
    finished(state, cookie, id, "?limit=500").await
}

fn messages(job: &Value, code: &str) -> Vec<String> {
    job["result"]["findings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| f["code"] == code)
        .map(|f| f["message"].as_str().unwrap().to_owned())
        .collect()
}

#[tokio::test]
async fn a_dead_sites_pictures_come_from_its_archive() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state, cookie) = dead_site(dir.path()).await;
    let zip = uploads_zip(&BOTH);

    // In three parts, the second sent twice (its answer was lost).
    let id = begin(&state, &cookie, zip.len()).await;
    let (a, b) = (zip.len() / 3, zip.len() / 3 * 2);
    for (from, to) in [(0, a), (a, b), (a, b)] {
        let (status, body) = part(&state, &cookie, &id, from, &zip[from..to]).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["archive"]["received"], to);
        assert_eq!(body["archive"]["ready"], false);
    }
    // Not whole: no import with it yet.
    let (_, up) = upload(&state, &cookie, SAMPLE).await;
    let early = json!({ "upload_id": up["upload"]["id"], "uploads_archive_id": id });
    let (status, body) = start(&state, &cookie, early).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["field"], "uploads_archive_id");
    // A gap is refused, saying where to go on.
    let (status, body) = part(&state, &cookie, &id, b + 1, &zip[b + 1..]).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert!(
        body["error"]
            .as_str()
            .unwrap()
            .contains(&format!("first {b} of"))
    );
    let (status, body) = part(&state, &cookie, &id, b, &zip[b..]).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["archive"]["ready"], true);
    assert_eq!(body["archive"]["files"], 2);
    // The last part again, too.
    let (status, body) = part(&state, &cookie, &id, b, &zip[b..]).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["archive"]["ready"], true);

    let dry = run(&state, &cookie, &id, json!({ "dry_run": true })).await;
    assert!(messages(&dry, "media_not_in_archive").is_empty(), "{dry}");
    assert_eq!(state.imports.archives_held(), 1, "kept for the import");

    let job = run(&state, &cookie, &id, json!({})).await;
    assert_eq!(job["result"]["tally"]["media"]["created"], 2, "{job}");
    assert!(messages(&job, "media_failed").is_empty(), "{job}");
    assert_eq!(count(&store, MEDIA_TYPE).await, 2);
    assert_eq!(
        state.imports.archives_held(),
        0,
        "the import is done with it"
    );
    let left = std::fs::read_dir(dir.path().join("spool")).unwrap().count();
    assert_eq!(left, 0, "no file is left behind, nor was one ever named");
}

#[tokio::test]
async fn a_file_the_archive_lacks_is_fetched_and_reported() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state, cookie) = dead_site(dir.path()).await;
    let id = sent(&state, &cookie, &uploads_zip(&BOTH[..1])).await;

    let dry = run(&state, &cookie, &id, json!({ "dry_run": true })).await;
    let missing = messages(&dry, "media_not_in_archive");
    assert_eq!(missing.len(), 1, "{dry}");
    assert!(missing[0].contains(BOTH[1]), "{missing:?}");

    let job = run(&state, &cookie, &id, json!({})).await;
    let failed = messages(&job, "media_failed");
    assert_eq!(failed.len(), 1, "{job}");
    assert!(
        failed[0].contains("not in the uploads archive") && failed[0].contains("404"),
        "both reasons: {failed:?}"
    );
    assert_eq!(count(&store, MEDIA_TYPE).await, 1);
}

/// What an import stopped partway still needs is there for the next run.
#[tokio::test]
async fn an_archive_outlives_a_cancelled_import() {
    let dir = tempfile::tempdir().unwrap();
    let (_, mut state, cookie) = dead_site(dir.path()).await;
    state.imports = ImportJobs::with_stalled_media();
    let id = sent(&state, &cookie, &uploads_zip(&BOTH[..1])).await;
    let (_, up) = upload(&state, &cookie, SAMPLE).await;
    let body = json!({ "upload_id": up["upload"]["id"], "uploads_archive_id": id });
    let (status, body) = start(&state, &cookie, body).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    let job = body["job"]["id"].as_str().unwrap();
    // It waits for the picture the archive lacks, from a host that never answers.
    watch(&state, &cookie, job, |j| j["progress"]["step"] == "media").await;
    let (status, body) = cancel(&state, &cookie, job).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let ended = watch(&state, &cookie, job, |j| j["status"] != "running").await;
    assert_eq!(ended["status"], "cancelled", "{ended}");
    assert_eq!(state.imports.archives_held(), 1);
}

#[tokio::test]
async fn an_archive_that_cannot_be_used_is_refused_and_dropped() {
    let dir = tempfile::tempdir().unwrap();
    let (_, state, cookie) = dead_site(dir.path()).await;
    let id = begin(&state, &cookie, 20).await;
    let (status, body) = part(&state, &cookie, &id, 0, &[b'x'; 21]).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "past its size: {body}");
    let (status, body) = part(&state, &cookie, &id, usize::MAX, b"x").await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    let (status, body) = part(&state, &cookie, &id, 0, &[b'x'; 20]).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(body["error"].as_str().unwrap().contains("not a zip"));
    assert_eq!(state.imports.archives_held(), 0);
    // Asked again, as when that answer was lost on the way: the reason still.
    let (status, body) = part(&state, &cookie, &id, 0, &[b'x'; 20]).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(body["error"].as_str().unwrap().contains("not a zip"));

    let id = begin(&state, &cookie, 40 << 20).await;
    let (status, _) = part(&state, &cookie, &id, 0, &vec![0; (16 << 20) + 1]).await;
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
    let (status, body) = part(&state, &cookie, &id, 0, &vec![0; 16 << 20]).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let uri = format!("{ARCHIVES}/{id}");
    let (status, _) = send(&state, "DELETE", &uri, &cookie, None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(state.imports.archives_held(), 0);
}

#[tokio::test]
async fn an_archive_is_its_owners_and_only_administrators_send_one() {
    let dir = tempfile::tempdir().unwrap();
    let (store, state, admin) = dead_site(dir.path()).await;
    let zip = uploads_zip(&BOTH);
    let id = sent(&state, &admin, &zip).await;
    let uri = format!("{ARCHIVES}/{id}");

    seed_user(&store, "second", "hunter2hunter2", "administrator").await;
    let second = login_cookie(&state, "second").await;
    let (_, up) = upload(&state, &second, SAMPLE).await;
    let theirs = json!({ "upload_id": up["upload"]["id"], "uploads_archive_id": id });
    let (status, body) = start(&state, &second, theirs).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    assert_eq!(body["field"], "uploads_archive_id", "{body}");
    assert_eq!(
        part(&state, &second, &id, 0, &zip).await.0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        send(&state, "DELETE", &uri, &second, None).await.0,
        StatusCode::NOT_FOUND
    );

    for role in ["editor", "author", "contributor"] {
        seed_user(&store, role, "hunter2hunter2", role).await;
        let cookie = login_cookie(&state, role).await;
        for (status, body) in [
            send(
                &state,
                "POST",
                ARCHIVES,
                &cookie,
                Some(json!({ "size": 9 })),
            )
            .await,
            part(&state, &cookie, &id, 0, &zip).await,
            send(&state, "DELETE", &uri, &cookie, None).await,
        ] {
            assert_eq!(status, StatusCode::FORBIDDEN, "{role}: {body}");
            assert_eq!(body["error"], crate::import::ONLY_ADMINISTRATORS);
        }
    }
    assert_eq!(state.imports.archives_held(), 1);
}
