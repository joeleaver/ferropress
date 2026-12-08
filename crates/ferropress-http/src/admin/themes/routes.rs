//! The theme-editing admin routes (`docs/design/theme-editing-surface.md`, section 7.1):
//! parse the request, call [`service`](super::service), answer JSON. Query values are
//! taken as text and parsed here, so a bad one is a 400 naming its `field` rather than
//! the extractor's bare rejection.

use axum::Json;
use axum::body::Bytes;
use axum::extract::rejection::QueryRejection;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderValue, header};
use axum::response::{IntoResponse, Response};
use serde::Deserialize;

use super::service;
use super::wire::{
    ConflictFilesDto, DiffDto, DraftVersion, DraftWritten, Empty, FileContent, FileList, ForkTheme,
    ForkedDto, LineageDto, PublishDraft, PublishedRev, RebaseDraft, RebaseDto, ResetFiles,
    ResolveConflicts, ResolvedDto, RevertDto, RevertTo, RevisionDetail, RevisionPage, ThemeSummary,
    Validation, WriteFiles,
};
use crate::AppState;
use crate::admin::{AdminError, AdminJson, AuthedUser};

/// The most a draft write's body may be. The stored service's own limits (a text file at most
/// 1 MiB, an image or a font at most 16 MiB, 200 files a write) refuse a file past them with a
/// precise `problems` list, so this lets the largest single asset through, base64's
/// four-thirds and the JSON around it included, rather than answer a bare 413 first. A write
/// carrying more than that (several large assets at once) is refused with 413 and must be
/// split; the admin uploads one file a write, and the MCP tool says so.
pub const MAX_DRAFT_WRITE_BYTES: usize = 32 << 20;

/// `GET /admin/api/themes`.
pub async fn list(
    State(state): State<AppState>,
    who: AuthedUser,
) -> Result<Json<ThemeList>, AdminError> {
    Ok(Json(ThemeList {
        themes: service::list_themes(&state, &who).await?,
    }))
}

/// The theme list's body.
#[derive(Debug, serde::Serialize)]
pub struct ThemeList {
    pub themes: Vec<ThemeSummary>,
}

/// `?from=`, the state a read is of.
#[derive(Debug, Deserialize)]
pub struct FromQuery {
    pub from: Option<String>,
}

/// `GET /admin/api/themes/{id}/files?from=`.
pub async fn files(
    State(state): State<AppState>,
    who: AuthedUser,
    Path(id): Path<String>,
    query: Result<Query<FromQuery>, QueryRejection>,
) -> Result<Json<FileList>, AdminError> {
    let q = parse_query(query)?;
    Ok(Json(
        service::list_files(&state, &who, &id, q.from.as_deref()).await?,
    ))
}

/// `GET /admin/api/themes/{id}/files/{*path}?from=`.
pub async fn file(
    State(state): State<AppState>,
    who: AuthedUser,
    Path((id, path)): Path<(String, String)>,
    query: Result<Query<FromQuery>, QueryRejection>,
) -> Result<Json<FileContent>, AdminError> {
    let q = parse_query(query)?;
    Ok(Json(
        service::read_file(&state, &who, &id, &path, q.from.as_deref()).await?,
    ))
}

/// `PUT /admin/api/themes/{id}/draft`: write and delete files.
pub async fn write_draft(
    State(state): State<AppState>,
    who: AuthedUser,
    Path(id): Path<String>,
    AdminJson(body): AdminJson<WriteFiles>,
) -> Result<Json<DraftWritten>, AdminError> {
    Ok(Json(service::write_files(&state, &who, &id, &body).await?))
}

/// `?draft_version=` of a discard.
#[derive(Debug, Deserialize)]
pub struct DiscardQuery {
    pub draft_version: Option<String>,
}

/// `DELETE /admin/api/themes/{id}/draft?draft_version=`: discard the draft.
pub async fn discard_draft(
    State(state): State<AppState>,
    who: AuthedUser,
    Path(id): Path<String>,
    query: Result<Query<DiscardQuery>, QueryRejection>,
) -> Result<Json<Empty>, AdminError> {
    let q = parse_query(query)?;
    let version = match q.draft_version {
        Some(raw) => number(&raw, "draft_version")?,
        None => {
            return Err(AdminError::BadRequest(
                "draft_version is required: the version of the draft to discard".to_owned(),
            )
            .on_field("draft_version"));
        }
    };
    Ok(Json(
        service::discard_draft(&state, &who, &id, version).await?,
    ))
}

/// `POST /admin/api/themes/{id}/draft/reset`.
pub async fn reset_draft(
    State(state): State<AppState>,
    who: AuthedUser,
    Path(id): Path<String>,
    AdminJson(body): AdminJson<ResetFiles>,
) -> Result<Json<DraftVersion>, AdminError> {
    Ok(Json(service::reset_files(&state, &who, &id, &body).await?))
}

/// `POST /admin/api/themes/{id}/draft/resolve`: keep ours or take theirs.
pub async fn resolve_draft(
    State(state): State<AppState>,
    who: AuthedUser,
    Path(id): Path<String>,
    AdminJson(body): AdminJson<ResolveConflicts>,
) -> Result<Json<ResolvedDto>, AdminError> {
    Ok(Json(
        service::resolve_conflicts(&state, &who, &id, &body).await?,
    ))
}

/// `POST /admin/api/themes/{id}/validate?from=` (default `draft`).
pub async fn validate(
    State(state): State<AppState>,
    who: AuthedUser,
    Path(id): Path<String>,
    query: Result<Query<FromQuery>, QueryRejection>,
) -> Result<Json<Validation>, AdminError> {
    let q = parse_query(query)?;
    Ok(Json(
        service::validate(&state, &who, &id, q.from.as_deref()).await?,
    ))
}

/// `POST /admin/api/themes/{id}/publish`.
pub async fn publish(
    State(state): State<AppState>,
    who: AuthedUser,
    Path(id): Path<String>,
    AdminJson(body): AdminJson<PublishDraft>,
) -> Result<Json<PublishedRev>, AdminError> {
    Ok(Json(service::publish(&state, &who, &id, &body).await?))
}

/// `?limit=&before=&source=` of the timeline.
#[derive(Debug, Deserialize)]
pub struct RevisionsQuery {
    pub limit: Option<String>,
    pub before: Option<String>,
    pub source: Option<String>,
}

/// `GET /admin/api/themes/{id}/revisions?limit=&before=&source=`.
pub async fn revisions(
    State(state): State<AppState>,
    who: AuthedUser,
    Path(id): Path<String>,
    query: Result<Query<RevisionsQuery>, QueryRejection>,
) -> Result<Json<RevisionPage>, AdminError> {
    let q = parse_query(query)?;
    let limit = q
        .limit
        // A count past usize becomes usize::MAX, which the service's 1..=200 check refuses.
        .map(|raw| number(&raw, "limit").map(|n| usize::try_from(n).unwrap_or(usize::MAX)))
        .transpose()?;
    let before = q.before.map(|raw| number(&raw, "before")).transpose()?;
    Ok(Json(
        service::list_revisions(&state, &who, &id, limit, before, q.source.as_deref()).await?,
    ))
}

/// `GET /admin/api/themes/{id}/revisions/{n}`.
pub async fn revision(
    State(state): State<AppState>,
    who: AuthedUser,
    Path((id, n)): Path<(String, String)>,
) -> Result<Json<RevisionDetail>, AdminError> {
    let number = number(n.strip_prefix('r').unwrap_or(&n), "revision")?;
    Ok(Json(
        service::get_revision(&state, &who, &id, number).await?,
    ))
}

/// `?from=&to=` of a diff.
#[derive(Debug, Deserialize)]
pub struct DiffQuery {
    pub from: Option<String>,
    pub to: Option<String>,
}

/// `GET /admin/api/themes/{id}/diff?from=&to=`: both required.
pub async fn diff(
    State(state): State<AppState>,
    who: AuthedUser,
    Path(id): Path<String>,
    query: Result<Query<DiffQuery>, QueryRejection>,
) -> Result<Json<DiffDto>, AdminError> {
    let q = parse_query(query)?;
    let required = |value: Option<String>, field: &'static str| {
        value.ok_or_else(|| {
            AdminError::BadRequest(format!(
                "{field} is required: base, live, draft, a revision number, or another \
                 theme's revision as <theme>@<number>"
            ))
            .on_field(field)
        })
    };
    let from = required(q.from, "from")?;
    let to = required(q.to, "to")?;
    Ok(Json(service::diff(&state, &who, &id, &from, &to).await?))
}

/// `GET /admin/api/themes/{id}/conflicts`: each conflicted file's base, ours and theirs.
pub async fn conflicts(
    State(state): State<AppState>,
    who: AuthedUser,
    Path(id): Path<String>,
) -> Result<Json<ConflictFilesDto>, AdminError> {
    Ok(Json(service::conflicts(&state, &who, &id).await?))
}

/// `POST /admin/api/themes/{id}/revert`.
pub async fn revert(
    State(state): State<AppState>,
    who: AuthedUser,
    Path(id): Path<String>,
    AdminJson(body): AdminJson<RevertTo>,
) -> Result<Json<RevertDto>, AdminError> {
    Ok(Json(service::revert(&state, &who, &id, &body).await?))
}

/// `POST /admin/api/themes/{id}/rebase`: the body (`{"onto_disk_base": "<hash>"}` or
/// `{"onto_live": true}`) is optional; with none, or an empty one, the service picks the
/// target from the theme's state ([`service::rebase`]).
pub async fn rebase(
    State(state): State<AppState>,
    who: AuthedUser,
    Path(id): Path<String>,
    body: Bytes,
) -> Result<Json<RebaseDto>, AdminError> {
    let request: RebaseDraft = if body.iter().all(u8::is_ascii_whitespace) {
        RebaseDraft::default()
    } else {
        serde_json::from_slice(&body)
            .map_err(|e| AdminError::BadRequest(format!("invalid request body: {e}")))?
    };
    Ok(Json(service::rebase(&state, &who, &id, &request).await?))
}

/// `POST /admin/api/themes/{id}/fork`: copy a revision of the theme (or the built-in) into a
/// new store-owned theme.
pub async fn fork(
    State(state): State<AppState>,
    who: AuthedUser,
    Path(id): Path<String>,
    AdminJson(body): AdminJson<ForkTheme>,
) -> Result<Json<ForkedDto>, AdminError> {
    Ok(Json(service::fork(&state, &who, &id, &body).await?))
}

/// `GET /admin/api/themes/{id}/lineage`: the themes it came from and the themes forked from
/// it.
pub async fn lineage(
    State(state): State<AppState>,
    who: AuthedUser,
    Path(id): Path<String>,
) -> Result<Json<LineageDto>, AdminError> {
    Ok(Json(service::lineage(&state, &who, &id).await?))
}

/// `?format=&from=` of an export.
#[derive(Debug, Deserialize)]
pub struct ExportQuery {
    pub format: Option<String>,
    pub from: Option<String>,
}

/// `GET /admin/api/themes/{id}/export?format=patch&from=`: the changes of `from` (default
/// `live`) against its base, downloaded as a git-style patch (section 8.1). `format`
/// defaults to `patch`, the one format offered; the changed files themselves come with
/// MCP's `export_theme_changes` (and the CLI's `--into`). The patch is served as an
/// attachment of type `text/x-diff`, never rendered, so theme code in it never runs under
/// `/admin`.
pub async fn export(
    State(state): State<AppState>,
    who: AuthedUser,
    Path(id): Path<String>,
    query: Result<Query<ExportQuery>, QueryRejection>,
) -> Result<Response, AdminError> {
    let q = parse_query(query)?;
    match q.format.as_deref().map(str::trim) {
        None | Some("patch") => {}
        Some(other) => {
            return Err(AdminError::BadRequest(format!(
                "format {other:?} is not offered: use patch"
            ))
            .on_field("format"));
        }
    }
    let export = service::export(&state, &who, &id, q.from.as_deref()).await?;
    let filename = patch_filename(&export.theme, export.from, export.revision);
    Ok((
        [
            (
                header::CONTENT_TYPE,
                HeaderValue::from_static("text/x-diff; charset=utf-8"),
            ),
            (
                header::CONTENT_DISPOSITION,
                HeaderValue::from_str(&format!("attachment; filename=\"{filename}\""))
                    .expect("a patch file name is plain ASCII (patch_filename)"),
            ),
            (
                header::X_CONTENT_TYPE_OPTIONS,
                HeaderValue::from_static("nosniff"),
            ),
            (header::CACHE_CONTROL, HeaderValue::from_static("no-store")),
        ],
        export.patch,
    )
        .into_response())
}

/// The download's file name: `<theme>-live-r<n>.patch`, `<theme>-draft.patch` or
/// `<theme>-r<n>.patch`, with any character outside `[A-Za-z0-9._-]` of the theme id
/// replaced by `_`, so the name is always a valid, plain header value.
fn patch_filename(theme: &str, from: &str, revision: Option<u64>) -> String {
    let theme: String = theme
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let state = match (from, revision) {
        ("live", Some(n)) => format!("live-r{n}"),
        ("revision", Some(n)) => format!("r{n}"),
        (other, _) => other.to_owned(),
    };
    format!("{theme}-{state}.patch")
}

/// The query string as `T` (every field text), or 400.
fn parse_query<T>(query: Result<Query<T>, QueryRejection>) -> Result<T, AdminError> {
    query
        .map(|Query(q)| q)
        .map_err(|e| AdminError::BadRequest(format!("invalid query string: {e}")))
}

/// Query value `raw` of `field` as a whole number, or 400 naming the field.
fn number(raw: &str, field: &'static str) -> Result<u64, AdminError> {
    raw.trim().parse::<u64>().map_err(|_| {
        AdminError::BadRequest(format!("{field} is {raw:?}; give a whole number")).on_field(field)
    })
}
