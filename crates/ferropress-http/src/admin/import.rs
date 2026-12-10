//! The admin **Import** API: a WordPress export uploaded, then run as jobs (a dry run
//! first, then the import) that the Tools › Import screen watches. Authors and up
//! ([`Capability::ImportContent`](ferropress_core::role::Capability::ImportContent));
//! what an import writes is still only what the user's role may write
//! (docs/import.md, *Who may import what*).
//!
//! * `POST /admin/api/import/uploads?name=<file name>` — the export's bytes as the body
//!   (at most [`MAX_EXPORT_BYTES`]). 201 with `{ "upload": UploadInfo }`: its id and what
//!   it holds. A file that is not a WordPress export is a 400.
//! * `POST /admin/api/import/jobs` — `{ "upload_id", "dry_run", "overwrite",
//!   "author_role", "skip_not_permitted" }`. 202 with `{ "job": JobView }`, running. A 409
//!   while another import runs on the site.
//! * `GET /admin/api/import/jobs` — `{ "jobs": [JobView] }`, newest first, without their
//!   findings: the caller's, or everyone's for an Administrator.
//! * `GET /admin/api/import/jobs/{id}?offset=&limit=&level=` — `{ "job": JobView }`:
//!   its progress while it runs, then what it did and a page of its findings.
//!
//! The work is [`crate::import::jobs`]'s, which MCP's import tools call too.

use std::time::Duration;

use axum::Json;
use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};

use super::{AdminError, AdminJson, AuthedUser};
use crate::AppState;
use crate::import::jobs::{FindingsQuery, JobView, StartImport, UploadInfo};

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

/// `POST /admin/api/import/jobs` body.
#[derive(Deserialize)]
pub struct StartBody {
    pub upload_id: String,
    #[serde(default)]
    pub dry_run: bool,
    #[serde(default)]
    pub overwrite: bool,
    #[serde(default)]
    pub author_role: Option<String>,
    #[serde(default)]
    pub skip_not_permitted: bool,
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
    let name = file_name(query.name.as_deref());
    let upload = state.imports.upload(&who, &name, body.to_vec()).await?;
    Ok((StatusCode::CREATED, Json(UploadResponse { upload })))
}

/// `POST /admin/api/import/jobs` — 202.
pub async fn start(
    State(state): State<AppState>,
    who: AuthedUser,
    AdminJson(body): AdminJson<StartBody>,
) -> Result<(StatusCode, Json<JobResponse>), AdminError> {
    let job = state.imports.start(
        &state,
        &who,
        StartImport {
            upload_id: body.upload_id,
            dry_run: body.dry_run,
            overwrite: body.overwrite,
            author_role: body.author_role,
            skip_not_permitted: body.skip_not_permitted,
        },
    )?;
    Ok((StatusCode::ACCEPTED, Json(JobResponse { job })))
}

/// `GET /admin/api/import/jobs`.
pub async fn list(
    State(state): State<AppState>,
    who: AuthedUser,
) -> Result<Json<JobList>, AdminError> {
    who.require(ferropress_core::role::Capability::ImportContent)?;
    Ok(Json(JobList {
        jobs: state.imports.list(&who),
    }))
}

/// `GET /admin/api/import/jobs/{id}`.
pub async fn get(
    State(state): State<AppState>,
    who: AuthedUser,
    Path(id): Path<String>,
    Query(query): Query<FindingsQuery>,
) -> Result<Json<JobResponse>, AdminError> {
    who.require(ferropress_core::role::Capability::ImportContent)?;
    let job = state.imports.get(&who, &id, &query, Duration::ZERO).await?;
    Ok(Json(JobResponse { job }))
}
