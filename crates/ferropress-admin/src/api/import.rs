//! WordPress import (Administrators only). Mirrors `ferropress-http/src/admin/import.rs` and
//! the job view in `ferropress-http/src/import/jobs/view.rs`.

use std::collections::BTreeMap;

use gloo_net::http::Request;
use serde::{Deserialize, Serialize};
use web_sys::RequestCredentials;

use super::{
    ApiError, ErrorBody, NETWORK_ERROR, SaveError, classify, encode_query, rejection_from,
};

/// What an uploaded export holds.
#[derive(Clone, PartialEq, Debug, Default, Deserialize)]
#[serde(default)]
pub struct ExportCounts {
    pub authors: usize,
    pub terms: usize,
    pub posts: usize,
    pub pages: usize,
    pub media: usize,
    pub comments: usize,
    pub menus: usize,
}

/// An export held on the server, ready to run.
#[derive(Clone, PartialEq, Debug, Default, Deserialize)]
#[serde(default)]
pub struct ImportUpload {
    pub id: String,
    pub name: String,
    pub size: u64,
    pub title: String,
    pub site_url: String,
    pub counts: ExportCounts,
}

/// How far a job has got.
#[derive(Clone, PartialEq, Debug, Default, Deserialize)]
#[serde(default)]
pub struct ImportProgress {
    pub step: String,
    pub step_number: usize,
    pub steps: usize,
    pub done: usize,
    pub total: usize,
}

/// What happened to one kind of object.
#[derive(Clone, PartialEq, Debug, Default, Deserialize)]
#[serde(default)]
pub struct ImportTally {
    pub created: usize,
    pub updated: usize,
    pub unchanged: usize,
    pub adopted: usize,
    pub conflicts: usize,
    pub failed: usize,
    pub skipped: usize,
}

#[derive(Clone, PartialEq, Debug, Default, Deserialize)]
#[serde(default)]
pub struct FindingSubject {
    pub kind: String,
    pub wp_id: Option<u64>,
    pub label: String,
}

/// One thing the import reports about one object.
#[derive(Clone, PartialEq, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Finding {
    /// `error`, `warning` or `note`.
    pub level: String,
    pub code: String,
    pub subject: FindingSubject,
    pub message: String,
    pub detail: Option<String>,
}

#[derive(Clone, PartialEq, Debug, Default, Deserialize)]
#[serde(default)]
pub struct CodeCount {
    pub code: String,
    pub level: String,
    pub count: usize,
}

/// What a finished job did.
#[derive(Clone, PartialEq, Debug, Default, Deserialize)]
#[serde(default)]
pub struct ImportResult {
    pub wrote: bool,
    pub tally: BTreeMap<String, ImportTally>,
    pub errors: usize,
    pub warnings: usize,
    pub notes: usize,
    pub codes: Vec<CodeCount>,
    pub findings_total: usize,
    pub findings_offset: usize,
    pub findings: Vec<Finding>,
}

/// An import job.
#[derive(Clone, PartialEq, Debug, Default, Deserialize)]
#[serde(default)]
pub struct ImportJob {
    pub id: String,
    /// `running`, `done`, `cancelled` (stopped partway; `result` is what it did before
    /// then) or `failed`.
    pub status: String,
    pub started_by: String,
    /// Who cancelled it: while it is still `running`, it is stopping.
    pub cancelled_by: Option<String>,
    pub upload: ImportUpload,
    pub dry_run: bool,
    pub overwrite: bool,
    /// Whether it converts every unchanged post and page again.
    pub reconvert: bool,
    /// Whether it fetches images posts show from other sites into the media library.
    #[serde(default)]
    pub fetch_external_images: bool,
    pub author_role: String,
    /// The page it makes the posts page, by its path on the old site (`news/blog`).
    pub posts_page: Option<String>,
    pub started_at: i64,
    pub finished_at: Option<i64>,
    pub progress: ImportProgress,
    pub error: Option<String>,
    pub result: Option<ImportResult>,
}

/// What to run on an upload.
#[derive(Serialize, Clone, PartialEq, Debug)]
pub struct StartImport {
    pub upload_id: String,
    pub dry_run: bool,
    pub overwrite: bool,
    /// Convert every unchanged post and page again.
    pub reconvert: bool,
    /// Download the images posts show from other sites into the media library.
    pub fetch_external_images: bool,
    pub author_role: String,
    /// The page to make the posts page, by its path on the old site (`blog`); left out
    /// when none is named.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub posts_page: Option<String>,
}

#[derive(Deserialize)]
struct UploadResponse {
    upload: ImportUpload,
}

#[derive(Deserialize)]
struct JobResponse {
    job: ImportJob,
}

#[derive(Deserialize)]
struct JobList {
    jobs: Vec<ImportJob>,
}

/// `POST /admin/api/import/uploads` — the picked file itself is the body.
pub async fn upload_export(file: &web_sys::File) -> Result<ImportUpload, SaveError> {
    let url = format!(
        "/admin/api/import/uploads?name={}",
        encode_query(&file.name())
    );
    let req = Request::post(&url)
        .credentials(RequestCredentials::SameOrigin)
        .header("Content-Type", "application/xml")
        .body(file.clone())
        .map_err(|e| SaveError::unattributed(e.to_string()))?;
    let resp = req
        .send()
        .await
        .map_err(|_| SaveError::unattributed(NETWORK_ERROR))?;
    if !resp.ok() {
        return Err(super::classify_save(resp).await);
    }
    resp.json::<UploadResponse>()
        .await
        .map(|r| r.upload)
        .map_err(|e| SaveError::unattributed(e.to_string()))
}

/// Why a job was not started.
#[derive(Clone, PartialEq, Debug)]
pub enum StartError {
    /// Another import is running on the site (the server's message, and that job).
    Busy {
        message: String,
        running: Box<ImportJob>,
    },
    /// Anything else.
    Refused(SaveError),
}

/// The 409 of a start refused because another import is running.
#[derive(Deserialize)]
struct BusyBody {
    #[serde(default)]
    error: String,
    running_job: ImportJob,
}

/// A refused start's answer: busy when it names the running job.
fn start_refusal(status: u16, body: &str) -> StartError {
    if status == 401 {
        return StartError::Refused(SaveError::Unauthorized);
    }
    if status == 409
        && let Ok(busy) = serde_json::from_str::<BusyBody>(body)
    {
        return StartError::Busy {
            message: busy.error,
            running: Box::new(busy.running_job),
        };
    }
    StartError::Refused(SaveError::Rejected(rejection_from(
        status,
        serde_json::from_str::<ErrorBody>(body).ok(),
    )))
}

/// `POST /admin/api/import/jobs` — the job, running.
pub async fn start_import(body: &StartImport) -> Result<ImportJob, StartError> {
    let refused = |m: String| StartError::Refused(SaveError::unattributed(m));
    let resp = Request::post("/admin/api/import/jobs")
        .credentials(RequestCredentials::SameOrigin)
        .json(body)
        .map_err(|e| refused(e.to_string()))?
        .send()
        .await
        .map_err(|_| refused(NETWORK_ERROR.to_owned()))?;
    if !resp.ok() {
        let text = resp.text().await.unwrap_or_default();
        return Err(start_refusal(resp.status(), &text));
    }
    resp.json::<JobResponse>()
        .await
        .map(|r| r.job)
        .map_err(|e| refused(e.to_string()))
}

/// `POST /admin/api/import/jobs/{id}/cancel` — the job, stopping (or stopped).
pub async fn cancel_import(id: &str) -> Result<ImportJob, ApiError> {
    let url = format!("/admin/api/import/jobs/{}/cancel", encode_query(id));
    let resp = Request::post(&url)
        .credentials(RequestCredentials::SameOrigin)
        .send()
        .await
        .map_err(|_| ApiError::Message(NETWORK_ERROR.to_owned()))?;
    if !resp.ok() {
        return Err(classify(resp).await);
    }
    resp.json::<JobResponse>()
        .await
        .map(|r| r.job)
        .map_err(|e| ApiError::Message(e.to_string()))
}

/// `GET /admin/api/import/jobs/{id}` with a page of findings: `limit` of them from
/// `offset`, of `level` (`""`: every level).
pub async fn get_import_job(
    id: &str,
    offset: usize,
    limit: usize,
    level: &str,
) -> Result<ImportJob, ApiError> {
    let mut url = format!(
        "/admin/api/import/jobs/{}?offset={offset}&limit={limit}",
        encode_query(id)
    );
    if !level.is_empty() {
        url.push_str(&format!("&level={}", encode_query(level)));
    }
    let resp = get(&url).await?;
    resp.json::<JobResponse>()
        .await
        .map(|r| r.job)
        .map_err(|e| ApiError::Message(e.to_string()))
}

/// `GET /admin/api/import/jobs` — newest first, without findings.
pub async fn list_import_jobs() -> Result<Vec<ImportJob>, ApiError> {
    let resp = get("/admin/api/import/jobs").await?;
    resp.json::<JobList>()
        .await
        .map(|r| r.jobs)
        .map_err(|e| ApiError::Message(e.to_string()))
}

async fn get(url: &str) -> Result<gloo_net::http::Response, ApiError> {
    let resp = Request::get(url)
        .credentials(RequestCredentials::SameOrigin)
        .send()
        .await
        .map_err(|_| ApiError::Message(NETWORK_ERROR.to_owned()))?;
    if !resp.ok() {
        return Err(classify(resp).await);
    }
    Ok(resp)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_servers_job() {
        let json = r#"{"job":{"id":"a1","status":"done","started_by":"jane",
            "upload":{"id":"u1","name":"blog.xml","size":1200,"title":"Blog",
              "site_url":"https://old.example","counts":{"authors":2,"terms":3,"posts":5,
              "pages":1,"media":2,"comments":4,"menus":1}},
            "dry_run":true,"overwrite":false,"author_role":"author",
            "started_at":1,"finished_at":2,
            "progress":{"step":"redirects","step_number":7,"steps":7,"done":3,"total":3},
            "error":null,
            "result":{"wrote":false,
              "tally":{"post":{"created":5,"updated":0,"unchanged":0,"adopted":0,"conflicts":0,"failed":0,"skipped":0}},
              "errors":0,"warnings":1,"notes":0,
              "codes":[{"code":"shortcode_removed","level":"warning","count":1}],
              "findings_total":1,"findings_offset":0,
              "findings":[{"level":"warning","code":"shortcode_removed",
                "subject":{"kind":"post","wp_id":12,"label":"Hello"},"message":"Removed.","detail":"[x]"}]}}}"#;
        let job: JobResponse = serde_json::from_str(json).unwrap();
        let job = job.job;
        assert_eq!(job.upload.counts.posts, 5);
        assert_eq!(job.progress.step_number, 7);
        let result = job.result.unwrap();
        assert!(!result.wrote);
        assert_eq!(result.tally["post"].created, 5);
        assert_eq!(result.findings[0].subject.wp_id, Some(12));
        assert_eq!(result.findings[0].detail.as_deref(), Some("[x]"));
    }

    #[test]
    fn a_running_job_has_no_result() {
        let job: ImportJob =
            serde_json::from_str(r#"{"id":"a","status":"running","result":null}"#).unwrap();
        assert_eq!(job.status, "running");
        assert!(job.result.is_none());
    }

    #[test]
    fn a_busy_refusal_carries_the_running_job() {
        let body = r#"{"error":"an import is already running on this site: jane's import of blog.xml",
            "running_job":{"id":"j1","status":"running","started_by":"jane","cancelled_by":null,
              "upload":{"name":"blog.xml"},"dry_run":false,"result":null}}"#;
        match start_refusal(409, body) {
            StartError::Busy { message, running } => {
                assert!(message.contains("jane's import"));
                assert_eq!(running.id, "j1");
                assert_eq!(running.upload.name, "blog.xml");
                assert_eq!(running.cancelled_by, None);
            }
            other => panic!("not busy: {other:?}"),
        }
        // Any other refusal keeps its message and field.
        match start_refusal(400, r#"{"error":"bad role","field":"author_role"}"#) {
            StartError::Refused(SaveError::Rejected(r)) => {
                assert_eq!(r.message, "bad role");
                assert_eq!(r.field.as_deref(), Some("author_role"));
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(
            start_refusal(401, ""),
            StartError::Refused(SaveError::Unauthorized)
        );
    }

    #[test]
    fn the_start_body_uses_the_servers_names() {
        let body = StartImport {
            upload_id: "u".to_owned(),
            dry_run: true,
            overwrite: false,
            reconvert: true,
            fetch_external_images: true,
            author_role: "author".to_owned(),
            posts_page: None,
        };
        assert_eq!(
            serde_json::to_value(&body).unwrap(),
            serde_json::json!({"upload_id":"u","dry_run":true,"overwrite":false,
                "reconvert":true,"fetch_external_images":true,"author_role":"author"})
        );
        let body = StartImport {
            posts_page: Some("blog".to_owned()),
            ..body
        };
        assert_eq!(serde_json::to_value(&body).unwrap()["posts_page"], "blog");
    }
}
