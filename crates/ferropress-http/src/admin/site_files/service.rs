//! The Site files service: every rule and write behind the admin Site files API, called by
//! the HTTP handlers in [`super`] and by MCP's site-file tools with the caller's
//! [`AuthedUser`]. The capability check is here, not in a handler.
//!
//! ## Upload, replace, delete
//!
//! * **Upload** checks the path ([`validate_path`]) and the bytes ([`validate_bytes`]),
//!   then, for a path no site file has yet, the claims ([`super::claims`]) and the
//!   [`MAX_FILES`] cap. The bytes go to the blob store under a fresh key first, then the row
//!   is created; a failure removes what was written, so nothing is left half-made.
//! * **Replace** is an upload to a path a site file already has, with `replace` set
//!   (without it the upload is refused, 409, so a file is never overwritten by mistake).
//!   The new bytes are written under a new key, the row is pointed at them in one update,
//!   and only then are the old bytes deleted: the URL answers with the old file until the
//!   update commits and the new one after, never with nothing.
//! * **Delete** removes the row (its id retired, never reused) and then the bytes. The path
//!   is free for anything else from then on.
//!
//! A row change reaches the public site through the site-file table's feed
//! (`ferropress_serve::site_files`). Bytes whose delete fails are logged and left behind;
//! no row names them, so they are never served.

use std::collections::HashMap;

use sha2::{Digest, Sha256};
use uuid::Uuid;

use ferropress_core::SITE_FILE_TYPE;
use ferropress_core::id_fence::delete_retiring_id;
use ferropress_core::ports::BlobKey;
use ferropress_core::role::Capability;
use ferropress_core::site_files::{
    BLOB_PREFIX, MAX_FILES, PATH_FIELD, validate_bytes, validate_path,
};
use ferropress_core::value::{FieldMap, Object, ObjectId, TypeName, Value, now_millis};

use super::super::{AdminError, AuthedUser, OnField};
use super::SiteFileRow;
use super::claims;
use crate::AppState;
use crate::fields::{datetime_field, str_field};

/// A file to publish, as the caller supplied it.
pub struct UploadSiteFile {
    /// The path to serve it at, as typed (`/tool.html`; a missing leading `/` is added).
    pub path: String,
    pub bytes: Vec<u8>,
    /// Replace the file already at `path`. Without it, a taken path is refused.
    pub replace: bool,
}

fn site_file_type() -> TypeName {
    TypeName::from(SITE_FILE_TYPE)
}

/// Every site file, sorted by path.
pub async fn list(state: &AppState, who: &AuthedUser) -> Result<Vec<SiteFileRow>, AdminError> {
    who.require(Capability::ManageSiteFiles)?;
    let mut rows: Vec<SiteFileRow> = state
        .store
        .scan(&site_file_type())
        .await?
        .iter()
        .map(row_of)
        .collect();
    rows.sort_by(|a, b| a.path.cmp(&b.path).then(a.id.cmp(&b.id)));
    Ok(rows)
}

/// Whether [`upload`] would take a new file at `path`, a site of `count` files, as far as can
/// be told without its bytes: the path and what else may hold it, and the [`MAX_FILES`] cap.
/// An import asks before it downloads the file, and in a dry run.
pub(crate) async fn check_new(
    state: &AppState,
    who: &AuthedUser,
    path: &str,
    count: usize,
) -> Result<(), AdminError> {
    who.require(Capability::ManageSiteFiles)?;
    let path = validate_path(path)?;
    let _guard = state.redirect_lock.lock().await;
    claims::check_free(state, &path).await?;
    check_room(count)
}

/// Refuse a new file on a site that holds `count` already, the most it may.
fn check_room(count: usize) -> Result<(), AdminError> {
    if count >= MAX_FILES {
        return Err(AdminError::Conflict(format!(
            "the site has {count} site files, the most it may hold ({MAX_FILES}); \
             delete one first"
        )));
    }
    Ok(())
}

/// Publish a file at a path, or replace the one there (see the [module docs](self)).
/// Answers whether a new file was created (`false`: replaced) and the file as stored.
pub async fn upload(
    state: &AppState,
    who: &AuthedUser,
    input: UploadSiteFile,
) -> Result<(bool, SiteFileRow), AdminError> {
    who.require(Capability::ManageSiteFiles)?;
    let path = validate_path(&input.path)?;
    validate_bytes(&path, &input.bytes)?;
    let byte_size = input.bytes.len() as u64;
    let sha256 = hex(&Sha256::digest(&input.bytes));

    let _guard = state.redirect_lock.lock().await;
    let existing = claims::site_file_at(state, &path).await?;
    match &existing {
        Some(_) if !input.replace => {
            return Err(AdminError::Conflict(format!(
                "a site file is already at {path}: replace it, or choose another path"
            )))
            .on_field(PATH_FIELD);
        }
        Some(_) => {}
        None => {
            claims::check_free(state, &path).await?;
            check_room(state.store.scan(&site_file_type()).await?.len())?;
        }
    }

    let blob_key = format!("{BLOB_PREFIX}{}", Uuid::now_v7());
    state
        .blobs
        .put(&BlobKey(blob_key.clone()), input.bytes)
        .await?;
    let now = now_millis();
    let mut fields: FieldMap = HashMap::new();
    fields.insert("blob_key".to_owned(), Value::String(blob_key.clone()));
    fields.insert(
        "content_type".to_owned(),
        Value::String(content_type(&path)),
    );
    fields.insert("byte_size".to_owned(), Value::U64(byte_size));
    fields.insert("sha256".to_owned(), Value::String(sha256));
    fields.insert("updated_at".to_owned(), Value::DateTime(now));

    let written = match &existing {
        Some(before) => replace(state, before, fields).await.map_err(Failed::undone),
        None => create(state, &path, fields, now).await,
    };
    let id = match written {
        Ok(id) => id,
        Err(Failed { error, row_kept }) => {
            // A row left in place still names the new bytes: keep them, so it serves.
            if !row_kept {
                discard_blob(state, &blob_key, "after a failed site-file write").await;
            }
            return Err(error);
        }
    };
    if let Some(before) = &existing
        && let Some(old) = str_field(before, "blob_key")
    {
        discard_blob(state, &old, "replaced by a new upload").await;
    }
    Ok((
        existing.is_none(),
        row_of(&state.store.get(&site_file_type(), id).await?),
    ))
}

/// A failed row write, and whether a row naming the new bytes was left in the store anyway
/// (a create whose undo failed too): then the bytes must stay.
struct Failed {
    error: AdminError,
    row_kept: bool,
}

impl Failed {
    fn undone(error: AdminError) -> Self {
        Self {
            error,
            row_kept: false,
        }
    }
}

/// Create the row for a new file at `path`, then settle the claims a write can only settle
/// after it lands: content written outside the admin meanwhile undoes it, and an automatic
/// redirect from the path is retired. Answers the new id.
async fn create(
    state: &AppState,
    path: &str,
    mut fields: FieldMap,
    now: i64,
) -> Result<ObjectId, Failed> {
    fields.insert("path".to_owned(), Value::String(path.to_owned()));
    fields.insert("created_at".to_owned(), Value::DateTime(now));
    let id = state
        .store
        .create(&site_file_type(), fields)
        .await
        .map_err(|e| match e {
            ferropress_core::error::CoreError::UniqueViolation { .. } => AdminError::Conflict(
                format!("a site file is already at {path}: replace it, or choose another path"),
            )
            .on_field(PATH_FIELD),
            other => other.into(),
        })
        .map_err(Failed::undone)?;
    let settled = match claims::check_no_content_at(state, path).await {
        Ok(()) => claims::settle_redirects(state, path).await,
        Err(clash) => Err(clash),
    };
    if let Err(error) = settled {
        if let Err(undo) = delete_retiring_id(state.store.as_ref(), &site_file_type(), id).await {
            tracing::error!(%path, error = %undo, "a refused site file's row couldn't be removed");
            return Err(Failed {
                error: undo.into(),
                row_kept: true,
            });
        }
        return Err(Failed::undone(error));
    }
    Ok(id)
}

/// Point the row `before` at the new bytes `fields` describe. Answers its id.
async fn replace(
    state: &AppState,
    before: &Object,
    fields: FieldMap,
) -> Result<ObjectId, AdminError> {
    state
        .store
        .update(&site_file_type(), before.id, fields)
        .await?;
    Ok(before.id)
}

/// Delete a site file: its row, then its bytes. A missing id is a 404.
pub async fn delete(state: &AppState, who: &AuthedUser, id: u64) -> Result<(), AdminError> {
    who.require(Capability::ManageSiteFiles)?;
    let _guard = state.redirect_lock.lock().await;
    let id = ObjectId(id);
    let row = state.store.get(&site_file_type(), id).await?;
    delete_retiring_id(state.store.as_ref(), &site_file_type(), id).await?;
    if let Some(key) = str_field(&row, "blob_key") {
        discard_blob(state, &key, "its site file was deleted").await;
    }
    Ok(())
}

/// Delete bytes no row names any more; a failure is logged, never answered (nothing serves
/// them).
async fn discard_blob(state: &AppState, key: &str, why: &str) {
    if let Err(e) = state.blobs.delete(&BlobKey(key.to_owned())).await {
        tracing::error!(error = %e, blob_key = key, "could not delete site-file bytes ({why})");
    }
}

/// The `Content-Type` a valid path is served with.
fn content_type(path: &str) -> String {
    ferropress_core::site_files::kind_of(path)
        .map(|k| k.content_type.to_owned())
        .unwrap_or_default()
}

/// A stored row as the API shows it.
pub(crate) fn row_of(row: &Object) -> SiteFileRow {
    SiteFileRow {
        id: row.id.0,
        path: str_field(row, "path").unwrap_or_default(),
        content_type: str_field(row, "content_type").unwrap_or_default(),
        byte_size: match row.get("byte_size") {
            Some(Value::U64(n)) => *n,
            _ => 0,
        },
        sha256: str_field(row, "sha256").unwrap_or_default(),
        created_at: datetime_field(row, "created_at"),
        updated_at: datetime_field(row, "updated_at"),
    }
}

/// Lowercase hex.
fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
