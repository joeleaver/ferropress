//! The admin **Forms** API (`docs/design/forms.md`, 3.3): forms, and the inbox of what
//! visitors submitted. Everything needs [`Capability::ManageForms`] (Editors and
//! Administrators) but the embed picker, which any author may read: embedding a form
//! sends nothing anywhere.
//!
//! Forms, by uuid:
//! * `GET /admin/api/forms` — every form out of the trash, newest first, with where it
//!   shows and its submission counts; `GET /admin/api/forms/trash` — those in it.
//! * `GET /admin/api/forms/embeddable` — every form an author may embed (the post
//!   editor's picker; any role that writes content).
//! * `POST /admin/api/forms` — create one (201): `{title, status, body, settings}`.
//! * `GET /admin/api/forms/{uuid}` — one, with its body, settings, actions and columns.
//! * `PUT /admin/api/forms/{uuid}` — save it: `{rev, title?, status?, body?, settings?}`;
//!   a stale `rev` is a 409. Never changes its actions.
//! * `POST …/{uuid}/trash`, `…/restore`, `…/duplicate` (`{title?}`, 201).
//! * `DELETE /admin/api/forms/{uuid}` — delete for good, from the trash only and never
//!   while embedded (409); answers how many submissions went with it.
//!
//! Submissions, by uuid:
//! * `GET /admin/api/form-submissions?form&verdict&read&from&to&q&cursor&limit` — a page,
//!   newest first; `q` finds a value across forms (access and erasure requests).
//! * `GET /admin/api/form-submissions/{uuid}` — one, under its own labels, with its
//!   deliveries.
//! * `POST /admin/api/form-submissions/mark` — `{uuids, mark}`: read, unread, spam,
//!   not_spam.
//! * `POST /admin/api/form-submissions/delete` — `{uuids}` or `{filter}`: for good, there
//!   is no trash for personal data.
//! * `GET /admin/api/form-submissions/export?format=csv|json&…filter` — a download.
//!
//! The handlers only parse and shape; every rule is [`ferropress_serve::forms`]'s and the
//! capability checks are [`service`]'s and [`inbox`]'s, which MCP's form tools call too.

mod error;
pub mod inbox;
pub mod service;

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};
use serde_json::json;

use ferropress_core::forms::FormStatus;
use ferropress_serve::forms::submissions::{ExportFormat, Mark};

use super::{AdminError, AdminJson, AuthedUser};
use crate::AppState;
use inbox::{DeleteTarget, Filter, SubmissionList, SubmissionView};
use service::{EmbeddableForm, FormArgs, FormDetail, FormPatch, FormSummary};

/// `GET /admin/api/forms` and `…/trash` body.
#[derive(Serialize)]
pub struct FormList {
    pub forms: Vec<FormSummary>,
}

/// `POST /admin/api/forms` body.
#[derive(Deserialize)]
pub struct CreateBody {
    pub title: String,
    #[serde(default = "open")]
    pub status: FormStatus,
    pub body: serde_json::Value,
    #[serde(default)]
    pub settings: Option<serde_json::Value>,
}

fn open() -> FormStatus {
    FormStatus::Open
}

/// `PUT /admin/api/forms/{uuid}` body.
#[derive(Deserialize)]
pub struct SaveBody {
    /// The rev the editor read.
    pub rev: u64,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub status: Option<FormStatus>,
    #[serde(default)]
    pub body: Option<serde_json::Value>,
    #[serde(default)]
    pub settings: Option<serde_json::Value>,
}

/// `POST /admin/api/forms/{uuid}/duplicate` body (`{}` for the default title).
#[derive(Deserialize, Default)]
pub struct DuplicateBody {
    #[serde(default)]
    pub title: Option<String>,
}

/// `GET /admin/api/forms`.
pub async fn list(
    State(state): State<AppState>,
    who: AuthedUser,
) -> Result<Json<FormList>, AdminError> {
    let forms = service::list(&state, &who, false).await?;
    Ok(Json(FormList { forms }))
}

/// `GET /admin/api/forms/trash`.
pub async fn list_trash(
    State(state): State<AppState>,
    who: AuthedUser,
) -> Result<Json<FormList>, AdminError> {
    let forms = service::list(&state, &who, true).await?;
    Ok(Json(FormList { forms }))
}

/// `GET /admin/api/forms/embeddable`.
pub async fn embeddable(
    State(state): State<AppState>,
    who: AuthedUser,
) -> Result<Json<serde_json::Value>, AdminError> {
    let forms: Vec<EmbeddableForm> = service::embeddable(&state, &who).await?;
    Ok(Json(json!({ "forms": forms })))
}

/// `POST /admin/api/forms` — 201 with the form.
pub async fn create(
    State(state): State<AppState>,
    who: AuthedUser,
    AdminJson(body): AdminJson<CreateBody>,
) -> Result<(StatusCode, Json<FormDetail>), AdminError> {
    let args = FormArgs {
        title: body.title,
        status: body.status,
        body: body.body,
        settings: body.settings,
    };
    let form = service::create(&state, &who, args).await?;
    Ok((StatusCode::CREATED, Json(form)))
}

/// `GET /admin/api/forms/{uuid}`.
pub async fn get_one(
    State(state): State<AppState>,
    who: AuthedUser,
    Path(uuid): Path<String>,
) -> Result<Json<FormDetail>, AdminError> {
    Ok(Json(service::get(&state, &who, &uuid).await?))
}

/// `PUT /admin/api/forms/{uuid}`.
pub async fn save(
    State(state): State<AppState>,
    who: AuthedUser,
    Path(uuid): Path<String>,
    AdminJson(body): AdminJson<SaveBody>,
) -> Result<Json<FormDetail>, AdminError> {
    let patch = FormPatch {
        title: body.title,
        status: body.status,
        body: body.body,
        settings: body.settings,
    };
    Ok(Json(
        service::update(&state, &who, &uuid, body.rev, patch).await?,
    ))
}

/// `POST /admin/api/forms/{uuid}/trash`.
pub async fn trash(
    State(state): State<AppState>,
    who: AuthedUser,
    Path(uuid): Path<String>,
) -> Result<Json<FormSummary>, AdminError> {
    Ok(Json(service::trash(&state, &who, &uuid).await?))
}

/// `POST /admin/api/forms/{uuid}/restore`.
pub async fn restore(
    State(state): State<AppState>,
    who: AuthedUser,
    Path(uuid): Path<String>,
) -> Result<Json<FormSummary>, AdminError> {
    Ok(Json(service::restore(&state, &who, &uuid).await?))
}

/// `POST /admin/api/forms/{uuid}/duplicate` — 201 with the copy.
pub async fn duplicate(
    State(state): State<AppState>,
    who: AuthedUser,
    Path(uuid): Path<String>,
    AdminJson(body): AdminJson<DuplicateBody>,
) -> Result<(StatusCode, Json<FormDetail>), AdminError> {
    let form = service::duplicate(&state, &who, &uuid, body.title).await?;
    Ok((StatusCode::CREATED, Json(form)))
}

/// `DELETE /admin/api/forms/{uuid}`.
pub async fn delete_permanently(
    State(state): State<AppState>,
    who: AuthedUser,
    Path(uuid): Path<String>,
) -> Result<Json<serde_json::Value>, AdminError> {
    let submissions = service::delete_permanently(&state, &who, &uuid).await?;
    Ok(Json(
        json!({ "deleted": uuid, "submissions_deleted": submissions }),
    ))
}

/// `GET /admin/api/form-submissions` query: a [`Filter`] and the page.
#[derive(Deserialize, Default)]
pub struct ListQuery {
    #[serde(flatten)]
    pub filter: Filter,
    #[serde(default)]
    pub cursor: Option<String>,
    #[serde(default)]
    pub limit: Option<usize>,
}

/// `GET /admin/api/form-submissions`.
pub async fn submissions(
    State(state): State<AppState>,
    who: AuthedUser,
    Query(query): Query<ListQuery>,
) -> Result<Json<SubmissionList>, AdminError> {
    Ok(Json(
        inbox::list(
            &state,
            &who,
            &query.filter,
            query.cursor.as_deref(),
            query.limit,
        )
        .await?,
    ))
}

/// `GET /admin/api/form-submissions/{uuid}`.
pub async fn submission(
    State(state): State<AppState>,
    who: AuthedUser,
    Path(uuid): Path<String>,
) -> Result<Json<SubmissionView>, AdminError> {
    Ok(Json(inbox::get(&state, &who, &uuid).await?))
}

/// `POST /admin/api/form-submissions/mark` body.
#[derive(Deserialize)]
pub struct MarkBody {
    pub uuids: Vec<String>,
    pub mark: Mark,
}

/// `POST /admin/api/form-submissions/mark`.
pub async fn mark(
    State(state): State<AppState>,
    who: AuthedUser,
    AdminJson(body): AdminJson<MarkBody>,
) -> Result<Json<serde_json::Value>, AdminError> {
    let changed = inbox::mark(&state, &who, &body.uuids, body.mark).await?;
    Ok(Json(json!({ "changed": changed })))
}

/// `POST /admin/api/form-submissions/delete` body: exactly one of the two.
#[derive(Deserialize)]
pub struct DeleteBody {
    #[serde(default)]
    pub uuids: Option<Vec<String>>,
    #[serde(default)]
    pub filter: Option<Filter>,
}

/// `POST /admin/api/form-submissions/delete`.
pub async fn delete_submissions(
    State(state): State<AppState>,
    who: AuthedUser,
    AdminJson(body): AdminJson<DeleteBody>,
) -> Result<Json<serde_json::Value>, AdminError> {
    let target = match (body.uuids, body.filter) {
        (Some(uuids), None) => DeleteTarget::Named(uuids),
        (None, Some(filter)) => DeleteTarget::Matching(filter),
        _ => {
            return Err(AdminError::BadRequest(
                "give either uuids or a filter".to_owned(),
            ));
        }
    };
    let deleted = inbox::delete(&state, &who, target).await?;
    Ok(Json(json!({ "deleted": deleted })))
}

/// `GET /admin/api/form-submissions/export` query.
#[derive(Deserialize)]
pub struct ExportQuery {
    pub format: ExportFormat,
    #[serde(flatten)]
    pub filter: Filter,
}

/// `GET /admin/api/form-submissions/export` — every submission the filter matches, as a
/// file to download.
pub async fn export(
    State(state): State<AppState>,
    who: AuthedUser,
    Query(query): Query<ExportQuery>,
) -> Result<Response, AdminError> {
    let page = inbox::export(&state, &who, &query.filter, query.format, None, None).await?;
    let (content_type, extension) = match query.format {
        ExportFormat::Csv => ("text/csv; charset=utf-8", "csv"),
        ExportFormat::Json => ("application/json", "json"),
    };
    let filename = match &query.filter.form {
        Some(form) => format!("form-{}-submissions.{extension}", file_safe(form)),
        None => format!("form-submissions.{extension}"),
    };
    Ok((
        [
            (header::CONTENT_TYPE, HeaderValue::from_static(content_type)),
            (
                header::CONTENT_DISPOSITION,
                HeaderValue::from_str(&format!("attachment; filename=\"{filename}\""))
                    .expect("the file name is plain ASCII (file_safe)"),
            ),
            (
                header::X_CONTENT_TYPE_OPTIONS,
                HeaderValue::from_static("nosniff"),
            ),
            (header::CACHE_CONTROL, HeaderValue::from_static("no-store")),
        ],
        page.content,
    )
        .into_response())
}

/// `value` with every character outside `[A-Za-z0-9_-]` replaced by `_`.
fn file_safe(value: &str) -> String {
    value
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '_' | '-') {
                c
            } else {
                '_'
            }
        })
        .collect()
}
