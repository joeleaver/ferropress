//! The theme routes' requests. Each one is same-origin with the session cookie, like
//! every admin call ([`super::super`]), and answers a typed value or a [`ThemeError`].

use gloo_net::http::{Request, RequestBuilder};
use serde::Serialize;
use serde::de::DeserializeOwned;
use web_sys::RequestCredentials;

use super::*;

/// Send `req` (with `body` as JSON, if any) and read the answer as `T`.
async fn send<T: DeserializeOwned, B: Serialize>(
    req: RequestBuilder,
    body: Option<&B>,
) -> Result<T, ThemeError> {
    let req = req.credentials(RequestCredentials::SameOrigin);
    let req = match body {
        Some(body) => req.json(body),
        None => req.build(),
    }
    .map_err(ThemeError::unreadable)?;
    answer(req).await
}

/// Send the built `req` and read the answer as `T`.
async fn answer<T: DeserializeOwned>(req: Request) -> Result<T, ThemeError> {
    let resp = req.send().await.map_err(|_| ThemeError::network())?;
    let status = resp.status();
    let text = resp.text().await.map_err(ThemeError::unreadable)?;
    if !(200..300).contains(&status) {
        return Err(ThemeError::from_response(status, &text));
    }
    serde_json::from_str(&text).map_err(ThemeError::unreadable)
}

/// `POST /admin/api/themes/import`: `archive`, a zip of a theme folder, becomes a new
/// store-owned theme. A refused archive or a failed gate answers 400 with `problems`.
pub async fn import_theme(archive: &[u8], message: &str) -> Result<ImportedTheme, ThemeError> {
    let req = Request::post(&import_path(message))
        .credentials(RequestCredentials::SameOrigin)
        .header("Content-Type", "application/zip")
        .body(js_sys::Uint8Array::from(archive))
        .map_err(ThemeError::unreadable)?;
    answer(req).await
}

async fn get<T: DeserializeOwned>(path: &str) -> Result<T, ThemeError> {
    send::<T, ()>(Request::get(path), None).await
}

/// `GET …/export?format=patch&from=`, read as text: the patch the download link
/// gives, so the export screen can show its size and first lines.
pub async fn export_patch(theme: &str, from: At) -> Result<String, ThemeError> {
    let req = Request::get(&export_path(theme, from))
        .credentials(RequestCredentials::SameOrigin)
        .build()
        .map_err(ThemeError::unreadable)?;
    let resp = req.send().await.map_err(|_| ThemeError::network())?;
    let status = resp.status();
    let text = resp.text().await.map_err(ThemeError::unreadable)?;
    if !(200..300).contains(&status) {
        return Err(ThemeError::from_response(status, &text));
    }
    Ok(text)
}

/// `GET /admin/api/themes`.
pub async fn list_themes() -> Result<Vec<ThemeSummary>, ThemeError> {
    get::<ThemeList>(THEMES_PATH).await.map(|l| l.themes)
}

/// `GET …/files?from=`.
pub async fn list_files(theme: &str, from: At) -> Result<Vec<FileEntry>, ThemeError> {
    get::<FileList>(&files_path(theme, from))
        .await
        .map(|l| l.files)
}

/// `GET …/files/{*path}?from=`.
pub async fn read_file(theme: &str, path: &str, from: At) -> Result<FileContent, ThemeError> {
    get(&file_path(theme, path, from)).await
}

/// `PUT …/draft`.
pub async fn write_files(theme: &str, body: &WriteFiles) -> Result<DraftWritten, ThemeError> {
    send(Request::put(&draft_path(theme)), Some(body)).await
}

/// `DELETE …/draft?draft_version=`.
pub async fn discard_draft(theme: &str, draft_version: u64) -> Result<(), ThemeError> {
    send::<serde_json::Value, ()>(Request::delete(&discard_path(theme, draft_version)), None)
        .await
        .map(|_| ())
}

/// `POST …/draft/reset`.
pub async fn reset_files(theme: &str, body: &ResetFiles) -> Result<DraftVersion, ThemeError> {
    send(Request::post(&reset_path(theme)), Some(body)).await
}

/// `POST …/draft/resolve`.
pub async fn resolve_conflicts(
    theme: &str,
    body: &ResolveConflicts,
) -> Result<Resolved, ThemeError> {
    send(Request::post(&resolve_path(theme)), Some(body)).await
}

/// `POST …/validate?from=`.
pub async fn validate(theme: &str, from: At) -> Result<Validation, ThemeError> {
    send::<_, ()>(Request::post(&validate_path(theme, from)), None).await
}

/// `POST …/publish`.
pub async fn publish(theme: &str, body: &PublishDraft) -> Result<PublishedRev, ThemeError> {
    send(Request::post(&publish_path(theme)), Some(body)).await
}

/// `GET …/revisions?limit=&before=&source=`.
pub async fn list_revisions(
    theme: &str,
    limit: usize,
    before: Option<u64>,
    source: Option<&str>,
) -> Result<RevisionPage, ThemeError> {
    get(&revisions_path(theme, limit, before, source)).await
}

/// `GET …/revisions/{n}`.
pub async fn get_revision(theme: &str, number: u64) -> Result<RevisionDetail, ThemeError> {
    get(&revision_path(theme, number)).await
}

/// `GET …/diff?from=&to=`.
pub async fn diff(theme: &str, from: At, to: At) -> Result<Diff, ThemeError> {
    get(&diff_path(theme, from, to)).await
}

/// `GET …/diff?from=&to=`, either side possibly another theme's revision.
pub async fn diff_sides(theme: &str, from: &Side, to: &Side) -> Result<Diff, ThemeError> {
    get(&diff_sides_path(theme, from, to)).await
}

/// `POST …/fork`.
pub async fn fork(theme: &str, body: &ForkTheme) -> Result<Forked, ThemeError> {
    send(Request::post(&fork_path(theme)), Some(body)).await
}

/// `GET …/lineage`.
pub async fn lineage(theme: &str) -> Result<Lineage, ThemeError> {
    get(&lineage_path(theme)).await
}

/// `DELETE /admin/api/themes/{id}`: refused for the active theme, a theme with a
/// folder, and the built-in, each with its reason.
pub async fn delete_theme(theme: &str) -> Result<(), ThemeError> {
    send::<serde_json::Value, ()>(Request::delete(&theme_path(theme)), None)
        .await
        .map(|_| ())
}

/// `POST …/restore`.
pub async fn restore_theme(theme: &str) -> Result<(), ThemeError> {
    send::<serde_json::Value, ()>(Request::post(&restore_path(theme)), None)
        .await
        .map(|_| ())
}

/// `GET /admin/api/themes/deleted`, the most recently deleted first.
pub async fn deleted_themes() -> Result<Vec<DeletedTheme>, ThemeError> {
    get::<DeletedThemeList>(DELETED_THEMES_PATH)
        .await
        .map(|l| l.themes)
}

/// `GET …/conflicts`.
pub async fn conflicts(theme: &str) -> Result<Vec<ConflictFile>, ThemeError> {
    get::<ConflictFiles>(&conflicts_path(theme))
        .await
        .map(|c| c.files)
}

/// `POST …/revert`.
pub async fn revert(theme: &str, body: &RevertTo) -> Result<RevertOutcome, ThemeError> {
    send(Request::post(&revert_path(theme)), Some(body)).await
}

/// `POST …/rebase`.
pub async fn rebase(theme: &str, body: &RebaseDraft) -> Result<Rebased, ThemeError> {
    send(Request::post(&rebase_path(theme)), Some(body)).await
}
