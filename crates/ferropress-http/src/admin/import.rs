//! The admin **Import** API: a WordPress export uploaded, then run as jobs (a dry run
//! first, then the import) that the Tools › Import screen watches. Administrators only
//! ([`Importer`]): every route answers anyone else 403, "only Administrators can import
//! a WordPress export" (docs/import.md, *Who may import*).
//!
//! * `POST /admin/api/import/uploads?name=<file name>` — the export's bytes as the body
//!   (at most [`MAX_EXPORT_BYTES`]). 201 with `{ "upload": UploadInfo }`: its id and what
//!   it holds. A file that is not a WordPress export is a 400.
//! * `POST /admin/api/import/jobs` — `{ "upload_id", "dry_run", "overwrite",
//!   "reconvert", "fetch_external_images", "author_role", "posts_page" }` (`reconvert`:
//!   convert every unchanged post and page again; `fetch_external_images`: download the
//!   images posts show from other sites into the media library; `posts_page`: the page
//!   to make the posts page, by its path on the old site, `blog`). 202 with `{ "job": JobView }`, running. While another import
//!   runs on the site, a 409 whose body also holds that job, `{ "error", "running_job":
//!   JobView }`: who started it, on which export, and how far it has got, so the caller
//!   can wait for it or cancel it.
//! * `GET /admin/api/import/jobs` — `{ "jobs": [JobView] }`, newest first, without their
//!   findings: every import on the site, whoever started it.
//! * `GET /admin/api/import/jobs/{id}?offset=&limit=&level=` — `{ "job": JobView }`:
//!   its progress while it runs, then what it did and a page of its findings.
//! * `POST /admin/api/import/jobs/{id}/cancel` — `{ "job": JobView }`: cancel a running
//!   job, whoever started it. It stops before its next object and ends `cancelled`, with
//!   the result of what it did before then; until it has stopped it is `running` with
//!   `cancelled_by` set. A 409 once it has ended.
//!
//! The work is [`crate::import::jobs`]'s, which MCP's import tools call too.

use std::time::Duration;

use axum::Json;
use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};

use super::{AdminError, AdminJson, AuthedUser};
use crate::AppState;
use crate::import::Importer;
use crate::import::jobs::{
    FindingsQuery, JobView, StartImport, StartRefused, UploadInfo, busy_message,
};

pub use crate::import::jobs::MAX_EXPORT_BYTES;

/// The longest file name kept for an upload.
const MAX_NAME_CHARS: usize = 200;

#[derive(Deserialize)]
pub struct UploadQuery {
    #[serde(default)]
    pub name: Option<String>,
}

#[derive(Serialize)]
pub struct UploadResponse {
    pub upload: UploadInfo,
}

#[derive(Serialize)]
pub struct JobResponse {
    pub job: JobView,
}

#[derive(Serialize)]
pub struct JobList {
    pub jobs: Vec<JobView>,
}

/// The 409 of a start refused because another import is running.
#[derive(Serialize)]
struct BusyBody {
    error: String,
    running_job: JobView,
}

impl IntoResponse for StartRefused {
    fn into_response(self) -> Response {
        match self {
            StartRefused::Busy(job) => (
                StatusCode::CONFLICT,
                Json(BusyBody {
                    error: busy_message(&job),
                    running_job: *job,
                }),
            )
                .into_response(),
            StartRefused::Invalid(e) => e.into_response(),
        }
    }
}

/// `POST /admin/api/import/jobs` body.
#[derive(Deserialize)]
pub struct StartBody {
    pub upload_id: String,
    #[serde(default)]
    pub dry_run: bool,
    #[serde(default)]
    pub overwrite: bool,
    /// Convert every unchanged post and page again (`Options::reconvert`).
    #[serde(default)]
    pub reconvert: bool,
    /// Download the images posts show from other sites (`Options::fetch_external_images`).
    #[serde(default)]
    pub fetch_external_images: bool,
    #[serde(default)]
    pub author_role: Option<String>,
    /// The page to make the posts page, by its path on the old site (`blog`).
    #[serde(default)]
    pub posts_page: Option<String>,
}

/// A file name as kept: trimmed, its folders dropped, at most [`MAX_NAME_CHARS`].
pub(crate) fn file_name(name: Option<&str>) -> String {
    let name = name.unwrap_or("").trim();
    let name = name.rsplit(['/', '\\']).next().unwrap_or(name).trim();
    let name: String = name
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_NAME_CHARS)
        .collect();
    if name.is_empty() {
        "export.xml".to_owned()
    } else {
        name
    }
}

/// `POST /admin/api/import/uploads` — 201.
pub async fn upload(
    State(state): State<AppState>,
    who: AuthedUser,
    Query(query): Query<UploadQuery>,
    body: Bytes,
) -> Result<(StatusCode, Json<UploadResponse>), AdminError> {
    let importer = Importer::authorize(&who)?;
    let name = file_name(query.name.as_deref());
    let upload = state
        .imports
        .upload(&importer, &name, body.to_vec())
        .await?;
    Ok((StatusCode::CREATED, Json(UploadResponse { upload })))
}

/// `POST /admin/api/import/jobs` — 202.
pub async fn start(
    State(state): State<AppState>,
    who: AuthedUser,
    AdminJson(body): AdminJson<StartBody>,
) -> Result<(StatusCode, Json<JobResponse>), StartRefused> {
    let importer = Importer::authorize(&who)?;
    let job = state.imports.start(
        &state,
        &importer,
        StartImport {
            upload_id: body.upload_id,
            dry_run: body.dry_run,
            overwrite: body.overwrite,
            reconvert: body.reconvert,
            fetch_external_images: body.fetch_external_images,
            author_role: body.author_role,
            posts_page: body.posts_page,
        },
    )?;
    Ok((StatusCode::ACCEPTED, Json(JobResponse { job })))
}

/// `GET /admin/api/import/jobs`.
pub async fn list(
    State(state): State<AppState>,
    who: AuthedUser,
) -> Result<Json<JobList>, AdminError> {
    let importer = Importer::authorize(&who)?;
    Ok(Json(JobList {
        jobs: state.imports.list(&importer),
    }))
}

/// `GET /admin/api/import/jobs/{id}`.
pub async fn get(
    State(state): State<AppState>,
    who: AuthedUser,
    Path(id): Path<String>,
    Query(query): Query<FindingsQuery>,
) -> Result<Json<JobResponse>, AdminError> {
    let importer = Importer::authorize(&who)?;
    let job = state
        .imports
        .get(&importer, &id, &query, Duration::ZERO)
        .await?;
    Ok(Json(JobResponse { job }))
}

/// `POST /admin/api/import/jobs/{id}/cancel`.
pub async fn cancel(
    State(state): State<AppState>,
    who: AuthedUser,
    Path(id): Path<String>,
) -> Result<Json<JobResponse>, AdminError> {
    let importer = Importer::authorize(&who)?;
    let job = state.imports.cancel(&importer, &id)?;
    Ok(Json(JobResponse { job }))
}
