//! A site file's path is claimed like a permalink: it holds its path alone, whichever was
//! written first.
//!
//! A new site file's path is refused when:
//!
//! * **the site answers it itself** with an explicit route or a reserved namespace (feeds,
//!   `robots.txt`, the sitemaps, `/media/…`, `/_fp/…`, the admin, MCP, the APIs;
//!   [`crate::route_paths::is_routed`]). 400;
//! * **the front page, a live term archive or the posts page's listing owns it**. 409;
//! * **a post or page uses it**, in any status (a draft would be hidden once published, and
//!   one in the trash keeps its path for its restore). 409;
//! * **an administrator's (manual) redirect starts there**: an administrator deletes it
//!   first. 409. An automatic redirect there (recorded when content left the path) is
//!   retired, as content taking the path retires it;
//! * **a media item's old path (alias) is there**. 409;
//! * **another site file is there**, unless the upload replaces it. 409.
//!
//! The other way round, every write that takes a public path refuses one a site file holds
//! (409): a post's slug or a page's path ([`ensure_free_for_content`], called from
//! `content_ops::ensure_no_manual_redirect_for`, which every post, page and term write
//! runs), a term archive's URLs (the same call), a redirect's source and a media alias.
//!
//! Date archives (`/2016/06`) and the feeds the page fallback claims end in digits or
//! `feed`, never in a file extension, so no site file path can be one.
//!
//! These checks run under [`AppState::redirect_lock`], which the post, page, term and
//! redirect writes hold over their own checks too, so two writes can't both pass. Content
//! written outside the admin doesn't take it, so the upload checks content again after its
//! write and undoes it on a clash.

use ferropress_core::query::{Compare, FilterSpec};
use ferropress_core::site_files::PATH_FIELD;
use ferropress_core::value::{Object, TypeName, Value};
use ferropress_core::{MEDIA_ALIAS_TYPE, SITE_FILE_TYPE};

use super::super::content_ops::{
    ensure_no_manual_redirect_for, in_use, occupants_of, retire_redirects_at,
};
use super::super::{AdminError, OnField};
use crate::AppState;

/// What a site file is called in a refusal another write gets.
pub(in crate::admin) const A_SITE_FILE: &str = "a site file";

/// The site file at `path` (absolute, as stored), if there is one.
pub(crate) async fn site_file_at(
    state: &AppState,
    path: &str,
) -> Result<Option<Object>, AdminError> {
    Ok(state
        .store
        .filter(FilterSpec {
            type_name: TypeName::from(SITE_FILE_TYPE),
            field: "path".to_owned(),
            op: Compare::Eq,
            value: Value::String(path.to_owned()),
            limit: Some(1),
        })
        .await?
        .into_iter()
        .next())
}

/// The 409 for a write that would take the path a site file is served at.
pub(crate) fn site_file_conflict(path: &str) -> AdminError {
    AdminError::Conflict(format!(
        "the site file {path:?} is served at this path; delete it (under Site files) to use the path for something else"
    ))
}

/// Refuse a public path (a trimmed path key such as `about/tool.html`, or an absolute
/// path) a site file holds. Every post, page and term write runs it, through
/// `content_ops::ensure_no_manual_redirect_for`; the redirect and media-alias writes call
/// it directly.
pub(crate) async fn ensure_free_for_content(
    state: &AppState,
    path: &str,
) -> Result<(), AdminError> {
    let abs = format!("/{}", path.trim_start_matches('/'));
    // Only a path with an allowed extension can be a site file's: skip the store read for
    // every other one (most content paths).
    if ferropress_core::site_files::kind_of(&abs).is_none() {
        return Ok(());
    }
    match site_file_at(state, &abs).await? {
        Some(_) => Err(site_file_conflict(&abs)),
        None => Ok(()),
    }
}

/// Check that a NEW site file may take `path` (valid, absolute, as stored): every rule in
/// the [module docs](self) but the last (the caller looks for a site file there itself).
/// The caller holds [`AppState::redirect_lock`].
pub(super) async fn check_free(state: &AppState, path: &str) -> Result<(), AdminError> {
    if crate::route_paths::is_routed(path) {
        return Err(AdminError::BadRequest(
            "the site answers this path itself (feeds, sitemaps, media, the admin or MCP), \
             so a file can't be served there"
                .to_owned(),
        ))
        .on_field(PATH_FIELD);
    }
    // Term archives are read from the store, not the live taxonomy table, which only the
    // feed updates: a term created a moment ago must already hold its path. (Under the
    // `redirect_lock` a term write takes too, so the two can't race.) A file's path always
    // ends in a file extension, so it can never be an archive's `/feed/` or `/page/{n}`.
    let key = path.trim_start_matches('/');
    if crate::admin::terms::all_term_archive_paths(state)
        .await?
        .contains(key)
        || crate::posts_listing_owns(state, path)
    {
        return Err(AdminError::Conflict(
            "the home page's listing or a category or tag archive is at this path".to_owned(),
        ))
        .on_field(PATH_FIELD);
    }
    check_no_content_at(state, path).await?;
    ensure_no_manual_redirect_for(state, path.trim_start_matches('/'), A_SITE_FILE)
        .await
        .on_field(PATH_FIELD)?;
    if media_alias_at(state, path).await? {
        return Err(AdminError::Conflict(
            "a media item's old path is this path (it redirects to the image); remove it \
             from the media item first"
                .to_owned(),
        ))
        .on_field(PATH_FIELD);
    }
    Ok(())
}

/// Refuse `path` when a post or page (any status) uses it, naming one in the trash.
pub(super) async fn check_no_content_at(state: &AppState, path: &str) -> Result<(), AdminError> {
    let key = path.trim_start_matches('/');
    if occupants_of(state, key).await?.is_empty() {
        return Ok(());
    }
    Err(in_use(state, "path", key, &[]).await?).on_field(PATH_FIELD)
}

/// After a new site file is written at `path`: retire any automatic redirect from it (the
/// file is live there now). The caller holds [`AppState::redirect_lock`].
pub(super) async fn settle_redirects(state: &AppState, path: &str) -> Result<(), AdminError> {
    retire_redirects_at(state, path.trim_start_matches('/')).await
}

/// Whether a media alias row holds `path`. A site file path holds nothing a URL escapes, so
/// its escaped form, the one aliases are stored in, is itself.
async fn media_alias_at(state: &AppState, path: &str) -> Result<bool, AdminError> {
    Ok(!state
        .store
        .filter(FilterSpec {
            type_name: TypeName::from(MEDIA_ALIAS_TYPE),
            field: "path".to_owned(),
            op: Compare::Eq,
            value: Value::String(path.to_owned()),
            limit: Some(1),
        })
        .await?
        .is_empty())
}
