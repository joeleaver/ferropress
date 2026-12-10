//! WordPress import (Authors and up). Mirrors `ferropress-http/src/admin/import.rs` and
//! the job view in `ferropress-http/src/import/jobs/view.rs`.

use std::collections::BTreeMap;

use gloo_net::http::Request;
use serde::{Deserialize, Serialize};
use web_sys::RequestCredentials;

use super::{ApiError, NETWORK_ERROR, SaveError, classify, encode_query, send_save};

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
    /// The permission preflight's dry run.
    pub checking: bool,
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

/// One kind of thing the importing user may not do.
#[derive(Clone, PartialEq, Debug, Default, Deserialize)]
#[serde(default)]
pub struct NotPermitted {
    pub kind: String,
    pub capability: String,
    pub what: String,
    pub count: usize,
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
    pub stopped: bool,
    pub wrote: bool,
    pub tally: BTreeMap<String, ImportTally>,
    pub not_permitted: Vec<NotPermitted>,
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
    /// `running`, `done` or `failed`.
    pub status: String,
    pub started_by: String,
    pub upload: ImportUpload,
    pub dry_run: bool,
    pub overwrite: bool,
    pub skip_not_permitted: bool,
    pub author_role: String,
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
    pub author_role: String,
    pub skip_not_permitted: bool,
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

/// `POST /admin/api/import/jobs` — the job, running.
pub async fn start_import(body: &StartImport) -> Result<ImportJob, SaveError> {
    send_save::<_, JobResponse>(Request::post("/admin/api/import/jobs"), body)
        .await
        .map(|r| r.job)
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
            "dry_run":true,"overwrite":false,"skip_not_permitted":false,"author_role":"author",
            "started_at":1,"finished_at":2,
            "progress":{"checking":false,"step":"redirects","step_number":7,"steps":7,"done":3,"total":3},
            "error":null,
            "result":{"stopped":true,"wrote":false,
              "tally":{"post":{"created":5,"updated":0,"unchanged":0,"adopted":0,"conflicts":0,"failed":0,"skipped":0}},
              "not_permitted":[{"kind":"author","capability":"manage_users","what":"matching or creating its account","count":2}],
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
        assert!(result.stopped);
        assert_eq!(result.tally["post"].created, 5);
        assert_eq!(result.not_permitted[0].capability, "manage_users");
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
    fn the_start_body_uses_the_servers_names() {
        let body = StartImport {
            upload_id: "u".to_owned(),
            dry_run: true,
            overwrite: false,
            author_role: "author".to_owned(),
            skip_not_permitted: false,
        };
        assert_eq!(
            serde_json::to_value(&body).unwrap(),
            serde_json::json!({"upload_id":"u","dry_run":true,"overwrite":false,
                "author_role":"author","skip_not_permitted":false})
        );
    }
}
