//! The Redirects service: every rule and write behind the admin Redirects API, callable
//! by any admin surface (the HTTP handlers in [`super`], and MCP's redirect tools) with the caller's
//! [`AuthedUser`] — the capability check is here, not in a handler.
//!
//! ## Rules
//!
//! The shape of each field — a local `from_path`; a local or `http(s)` `to_path`; a 301/302/
//! 307/308 status, default 301 — is [`ferropress_core::redirects`], shared with the serve
//! side and the admin SPA, and so is the one form a path is written in (the escaped form):
//! a path is read as typed (escapes decoded once), stored, compared and answered in that
//! form, and sending back a path exactly as this API answered it changes nothing. On top of
//! that, a redirect FROM a path is refused when:
//!
//! * **the site answers that path itself** with an explicit route (feeds, sitemap, media,
//!   the admin, the APIs; [`crate::route_paths`]) — the redirect could never fire. 400.
//! * **the front page or a live term archive owns it** (`/page/2`, `/category/news`): the
//!   serve path checks that first and shows the archive instead of any redirect. 409.
//! * **a post or page uses it**, in any status. Serving consults the redirect table
//!   BEFORE content, so a redirect there would hide the content; a draft is included
//!   because publishing it doesn't re-check. 409.
//! * **a site file is served there** (`super::super::site_files`): it is answered first. 409.
//! * **another redirect already starts there** (`from_path` is `@unique`): a clear 409,
//!   never an overwrite.
//! * **it would loop**: to itself, or round a chain of other redirects back to itself. 400.
//!
//! ## Automatic and manual rows
//!
//! Every row this API writes is **manual** ([`RedirectOrigin::Manual`]), and so is an
//! automatic row once edited here: the administrator has made it theirs. Rows recorded when
//! a post, page, category or tag moved are **automatic** (a row from before the origin was
//! stored reads as automatic too). A category or tag can't move onto the source of a manual
//! row either (409, as below); one moving onto an automatic row's source retires it. The
//! difference is what content writes may do at a redirect's source:
//!
//! * creating or moving a post or page onto the source of an **automatic** row retires
//!   that row: it only forwarded a URL content had left, and content is back;
//! * creating or moving a post or page onto the source of a **manual** row is refused (409,
//!   naming the redirect and saying an administrator must delete it first), in any status,
//!   a draft included. Content never deletes an administrator's redirect, and a user
//!   without [`Capability::ManageRedirects`] can't remove one by taking its path.
//!
//! So a redirect and a post or page never share a path, whichever is written first.
//!
//! ## Concurrency
//!
//! Writes run under [`AppState::redirect_lock`], so the uniqueness and loop checks hold
//! when the write lands. The admin's post and page writes take the same lock from their
//! own manual-redirect check until their path is written, so neither side's check can pass
//! before the other side's row commits. Content written outside the admin (a plugin, the
//! CLI) doesn't take it, so occupancy is checked again AFTER this API's write and the write
//! undone on a clash.

use std::collections::HashMap;

use ferropress_core::REDIRECT_TYPE;
use ferropress_core::error::CoreError;
use ferropress_core::id_fence::delete_retiring_id;
use ferropress_core::redirects::{
    self, DEFAULT_REDIRECT_STATUS, Destination, ESCAPED_PATHS_FIELD, FROM_FIELD, MANUAL_FIELD,
    RedirectOrigin, StoredPaths,
};
use ferropress_core::role::Capability;
use ferropress_core::value::{FieldMap, Object, ObjectId, TypeName, Value};

use super::super::content_ops::occupants_of;
use super::super::{AdminError, AuthedUser, OnField};
use super::RedirectRow;
use crate::AppState;
use crate::fields::str_field;

/// What a caller asks to store, as typed (or as this API answered it: the same thing).
#[derive(Debug, Clone, PartialEq)]
pub struct RedirectInput {
    pub from_path: String,
    pub to_path: String,
    /// `None`: the default, 301.
    pub status_code: Option<u32>,
}

/// A partial change to a stored redirect: each `None` keeps the stored value.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RedirectPatch {
    pub from_path: Option<String>,
    pub to_path: Option<String>,
    pub status_code: Option<u32>,
}

impl RedirectPatch {
    /// The full input this patch makes of the stored row `before`. A kept path is given in
    /// the escaped form ([`StoredPaths::of_row`], whichever form the row was written in),
    /// which the field rules read back as exactly that path.
    fn over(self, before: &Object) -> RedirectInput {
        let kept = row_of(before);
        RedirectInput {
            from_path: self.from_path.unwrap_or(kept.from_path),
            to_path: self.to_path.unwrap_or(kept.to_path),
            status_code: self.status_code.or(Some(kept.status_code)),
        }
    }
}

/// An input that passed the field rules, its paths in the escaped form.
struct Valid {
    paths: StoredPaths,
    status: u32,
}

/// One stored row, keyed for the uniqueness and loop checks.
struct TableRow {
    id: ObjectId,
    key: String,
    to: Destination,
}

/// Every redirect, sorted by `from_path`.
pub async fn list(state: &AppState, who: &AuthedUser) -> Result<Vec<RedirectRow>, AdminError> {
    who.require(Capability::ManageRedirects)?;
    let mut rows: Vec<RedirectRow> = state
        .store
        .scan(&redirect_type())
        .await?
        .iter()
        .map(row_of)
        .collect();
    rows.sort_by(|a, b| a.from_path.cmp(&b.from_path).then(a.id.cmp(&b.id)));
    Ok(rows)
}

/// Add a redirect; answers it as stored.
pub async fn create(
    state: &AppState,
    who: &AuthedUser,
    input: RedirectInput,
) -> Result<RedirectRow, AdminError> {
    who.require(Capability::ManageRedirects)?;
    let valid = validate(&input)?;
    check_source_is_free_of_the_site(state, &valid.paths.from).await?;

    let _guard = state.redirect_lock.lock().await;
    check_against_other_redirects(&valid, &table(state).await?, None)?;
    let id = state
        .store
        .create(&redirect_type(), fields_of(&valid))
        .await
        .map_err(unique_to_conflict)?;
    if let Err(clash) = check_no_content_at(state, &valid.paths.from).await {
        delete_retiring_id(state.store.as_ref(), &redirect_type(), id).await?;
        return Err(clash);
    }
    Ok(row_of(&state.store.get(&redirect_type(), id).await?))
}

/// Change a redirect (all three fields); answers it as stored. A missing id is a 404. The
/// row is manual from then on, an automatic one included.
pub async fn update(
    state: &AppState,
    who: &AuthedUser,
    id: u64,
    input: RedirectInput,
) -> Result<RedirectRow, AdminError> {
    who.require(Capability::ManageRedirects)?;
    let valid = validate(&input)?;
    check_source_is_free_of_the_site(state, &valid.paths.from).await?;

    let _guard = state.redirect_lock.lock().await;
    let id = ObjectId(id);
    let before = state.store.get(&redirect_type(), id).await?;
    write_update(state, id, &before, &valid).await
}

/// Change only the fields `patch` gives; the others keep their stored values. Otherwise
/// exactly [`update`]: the merged redirect passes every rule, and the row is manual from
/// then on. The stored row is read and merged under [`AppState::redirect_lock`], so a
/// concurrent write can't be lost between the read and the write; the site and content
/// checks then run under the lock too (they take no lock of their own), since they need
/// the merged source. A patch that changes nothing is refused (400) rather than quietly
/// making an automatic row manual.
pub async fn patch(
    state: &AppState,
    who: &AuthedUser,
    id: u64,
    patch: RedirectPatch,
) -> Result<RedirectRow, AdminError> {
    who.require(Capability::ManageRedirects)?;
    if patch == RedirectPatch::default() {
        return Err(AdminError::BadRequest(
            "give at least one of from_path, to_path or status_code to change".to_owned(),
        ));
    }
    let _guard = state.redirect_lock.lock().await;
    let id = ObjectId(id);
    let before = state.store.get(&redirect_type(), id).await?;
    let valid = validate(&patch.over(&before))?;
    check_source_is_free_of_the_site(state, &valid.paths.from).await?;
    write_update(state, id, &before, &valid).await
}

/// Write `valid` over the row `before`, after checking it against the other redirects, and
/// undo the write if content took the source meanwhile. The caller holds
/// [`AppState::redirect_lock`] and read `before` under it.
async fn write_update(
    state: &AppState,
    id: ObjectId,
    before: &Object,
    valid: &Valid,
) -> Result<RedirectRow, AdminError> {
    check_against_other_redirects(valid, &table(state).await?, Some(id))?;
    state
        .store
        .update(&redirect_type(), id, fields_of(valid))
        .await
        .map_err(unique_to_conflict)?;
    if let Err(clash) = check_no_content_at(state, &valid.paths.from).await {
        state
            .store
            .update(&redirect_type(), id, restorable_fields(before))
            .await?;
        return Err(clash);
    }
    Ok(row_of(&state.store.get(&redirect_type(), id).await?))
}

/// Remove a redirect, automatic ones included. A missing id is a 404.
pub async fn delete(state: &AppState, who: &AuthedUser, id: u64) -> Result<(), AdminError> {
    who.require(Capability::ManageRedirects)?;
    let _guard = state.redirect_lock.lock().await;
    let id = ObjectId(id);
    // Read first so a missing id is a 404 rather than whatever the store's delete says.
    state.store.get(&redirect_type(), id).await?;
    // Retired, never reused (`ferropress_core::id_fence`).
    delete_retiring_id(state.store.as_ref(), &redirect_type(), id).await?;
    Ok(())
}

/// The field rules ([`ferropress_core::redirects`]), each failure a 400 naming its field.
fn validate(input: &RedirectInput) -> Result<Valid, AdminError> {
    Ok(Valid {
        paths: StoredPaths {
            from: redirects::validate_source(&input.from_path)?,
            to: redirects::parse_destination(&input.to_path)?,
        },
        status: redirects::validate_status(input.status_code)?,
    })
}

/// Refuse a source (escaped form) the site itself answers before the redirect table, or that
/// content uses (see the module docs for why each wins). The site's routes and content are
/// keyed by decoded path, so they are asked about the decoded source.
async fn check_source_is_free_of_the_site(state: &AppState, from: &str) -> Result<(), AdminError> {
    let decoded = StoredPaths::decoded_from(from);
    if crate::route_paths::is_routed(&decoded) {
        return Err(AdminError::BadRequest(
            "the site answers this path itself (feeds, sitemap, media or the admin), \
             so a redirect from it would never be used"
                .to_owned(),
        ))
        .on_field(FROM_FIELD);
    }
    if crate::path_is_front_or_archive_owned(&state.taxonomies, &decoded) {
        return Err(AdminError::Conflict(
            "the home page's listing or a category/tag archive is at this path, \
             and it is shown instead of any redirect"
                .to_owned(),
        ))
        .on_field(FROM_FIELD);
    }
    if crate::posts_listing_owns(state, &decoded) {
        return Err(AdminError::Conflict(
            "the posts page's listing is at this path, and it is shown instead of any redirect"
                .to_owned(),
        ))
        .on_field(FROM_FIELD);
    }
    check_no_content_at(state, from).await?;
    // A site file is served before the redirect table, so a redirect from its path could
    // never fire.
    crate::admin::site_files::claims::ensure_free_for_content(state, &decoded)
        .await
        .on_field(FROM_FIELD)
}

/// Refuse a source (escaped form) a post or page (in any status) uses. Content is stored
/// under its decoded path.
async fn check_no_content_at(state: &AppState, from: &str) -> Result<(), AdminError> {
    let decoded = StoredPaths::decoded_from(from);
    let key = decoded.trim_start_matches('/');
    if !occupants_of(state, key).await?.is_empty() {
        return Err(AdminError::Conflict(
            "a post or page (published or not) uses this path, and it would be hidden; \
             change its slug first"
                .to_owned(),
        ))
        .on_field(FROM_FIELD);
    }
    // A post's or page's own comments feed (`<permalink>/feed`) is answered ahead of the
    // redirect table too.
    if let Some((base, _)) = ferropress_serve::entry_feed_path(&decoded)
        && !occupants_of(state, base).await?.is_empty()
    {
        return Err(AdminError::Conflict(
            "this is the comments feed of a post or page (published or not), \
             and it is shown instead of any redirect"
                .to_owned(),
        ))
        .on_field(FROM_FIELD);
    }
    Ok(())
}

/// Refuse a source another redirect (not `except`) already starts from, and a redirect
/// that would loop through the others.
fn check_against_other_redirects(
    valid: &Valid,
    table: &[TableRow],
    except: Option<ObjectId>,
) -> Result<(), AdminError> {
    let others = || table.iter().filter(|row| Some(row.id) != except);
    if others().any(|row| row.key == valid.paths.from) {
        return Err(AdminError::Conflict(redirects::SOURCE_TAKEN.to_owned())).on_field(FROM_FIELD);
    }
    let chains: HashMap<String, Destination> = others()
        .map(|row| (row.key.clone(), row.to.clone()))
        .collect();
    redirects::check_no_loop(&valid.paths.from, &valid.paths.to, &chains)?;
    Ok(())
}

/// Every stored redirect, keyed as the serve table keys it: its source in the escaped form
/// ([`StoredPaths::of_row`], whichever form the row was written in), the form a new source
/// is compared in.
async fn table(state: &AppState) -> Result<Vec<TableRow>, AdminError> {
    Ok(state
        .store
        .scan(&redirect_type())
        .await?
        .iter()
        .filter_map(|row| {
            let paths = StoredPaths::of_row(row)?;
            Some(TableRow {
                id: row.id,
                key: paths.from,
                to: paths.to,
            })
        })
        .collect())
}

/// The stored fields of a valid input: an administrator's row, so a manual one.
fn fields_of(valid: &Valid) -> FieldMap {
    let mut fields = valid.paths.fields();
    fields.insert("status_code".to_owned(), Value::U32(valid.status));
    fields.insert(MANUAL_FIELD.to_owned(), RedirectOrigin::Manual.stored());
    fields
}

/// The fields of `before`, to undo an update with. Its origin and its paths' form are
/// restored as they read (a row stored without either field was automatic, with decoded
/// paths, and is written back as such).
fn restorable_fields(before: &Object) -> FieldMap {
    let mut fields: FieldMap = ["from_path", "to_path", "status_code"]
        .into_iter()
        .filter_map(|f| Some((f.to_owned(), before.get(f)?.clone())))
        .collect();
    fields.insert(
        MANUAL_FIELD.to_owned(),
        RedirectOrigin::of_row(before).stored(),
    );
    fields.insert(
        ESCAPED_PATHS_FIELD.to_owned(),
        Value::Bool(redirects::is_escaped(before)),
    );
    fields
}

/// A stored row as the API shows it: its paths in the escaped form, whichever form the row
/// was written in, so what the API answers is what it takes.
fn row_of(row: &Object) -> RedirectRow {
    let (from_path, to_path) = match StoredPaths::of_row(row) {
        Some(paths) => (paths.from, paths.to.stored()),
        None => (
            str_field(row, "from_path").unwrap_or_default(),
            str_field(row, "to_path").unwrap_or_default(),
        ),
    };
    RedirectRow {
        id: row.id.0,
        from_path,
        to_path,
        status_code: match row.get("status_code") {
            Some(Value::U32(code)) => *code,
            _ => DEFAULT_REDIRECT_STATUS,
        },
        origin: RedirectOrigin::of_row(row),
    }
}

/// A `from_path` uniqueness failure the pre-check missed (a write outside this server, or
/// a moved page's automatic redirect landing in between) is still a 409 on the field.
fn unique_to_conflict(err: CoreError) -> AdminError {
    match err {
        CoreError::UniqueViolation { .. } => {
            AdminError::Conflict(redirects::SOURCE_TAKEN.to_owned()).on_field(FROM_FIELD)
        }
        other => other.into(),
    }
}

fn redirect_type() -> TypeName {
    TypeName::from(REDIRECT_TYPE)
}
