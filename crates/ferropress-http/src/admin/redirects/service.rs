//! The Redirects service: every rule and write behind the admin Redirects API, callable
//! by any admin surface (the HTTP handlers in [`super`] today, MCP next) with the caller's
//! [`AuthedUser`] — the capability check is here, not in a handler.
//!
//! ## Rules
//!
//! The shape of each field — a local `from_path`; a local or `http(s)` `to_path`; a 301/302/
//! 307/308 status, default 301 — is [`ferropress_core::redirects`], shared with the serve
//! side and the admin SPA. On top of that, a redirect FROM a path is refused when:
//!
//! * **the site answers that path itself** with an explicit route (feeds, sitemap, media,
//!   the admin, the APIs; [`crate::route_paths`]) — the redirect could never fire. 400.
//! * **the front page or a live term archive owns it** (`/page/2`, `/category/news`): the
//!   serve path checks that first and shows the archive instead of any redirect. 409.
//! * **a post or page uses it**, in any status. Serving consults the redirect table
//!   BEFORE content, and the content side keeps the invariant that live content is never
//!   a redirect source (creating or moving content onto a path deletes the redirect from
//!   it); a draft is included because publishing it doesn't re-check. So content wins,
//!   and the API refuses rather than write a row that would hide it. 409.
//! * **another redirect already starts there** (`from_path` is `@unique`): a clear 409,
//!   never an overwrite.
//! * **it would loop**: to itself, or round a chain of other redirects back to itself. 400.
//!
//! ## Concurrency
//!
//! Writes run under [`AppState::redirect_lock`], so the uniqueness and loop checks hold
//! when the write lands. A post or page can be created on the same path concurrently
//! (content writes don't take this lock), so occupancy is checked again AFTER the write and
//! the write undone on a clash: with the content side deleting any redirect from a path it
//! takes AFTER its own write, every interleaving ends with content winning.

use std::collections::HashMap;

use ferropress_core::REDIRECT_TYPE;
use ferropress_core::error::CoreError;
use ferropress_core::redirects::{
    self, DEFAULT_REDIRECT_STATUS, Destination, FROM_FIELD, lookup_key,
};
use ferropress_core::role::Capability;
use ferropress_core::value::{FieldMap, Object, ObjectId, TypeName, Value};

use super::super::content_ops::occupants_of;
use super::super::{AdminError, AuthedUser, OnField};
use super::RedirectRow;
use crate::AppState;
use crate::fields::str_field;

/// What a caller asks to store, as typed.
#[derive(Debug, Clone, PartialEq)]
pub struct RedirectInput {
    pub from_path: String,
    pub to_path: String,
    /// `None`: the default, 301.
    pub status_code: Option<u32>,
}

/// An input that passed the field rules, in canonical form.
struct Valid {
    from: String,
    to: Destination,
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
    check_source_is_free_of_the_site(state, &valid.from).await?;

    let _guard = state.redirect_lock.lock().await;
    check_against_other_redirects(&valid, &table(state).await?, None)?;
    let id = state
        .store
        .create(&redirect_type(), fields_of(&valid))
        .await
        .map_err(unique_to_conflict)?;
    if let Err(clash) = check_no_content_at(state, &valid.from).await {
        state.store.delete(&redirect_type(), id).await?;
        return Err(clash);
    }
    Ok(row_of(&state.store.get(&redirect_type(), id).await?))
}

/// Change a redirect (all three fields); answers it as stored. A missing id is a 404.
pub async fn update(
    state: &AppState,
    who: &AuthedUser,
    id: u64,
    input: RedirectInput,
) -> Result<RedirectRow, AdminError> {
    who.require(Capability::ManageRedirects)?;
    let valid = validate(&input)?;
    check_source_is_free_of_the_site(state, &valid.from).await?;

    let _guard = state.redirect_lock.lock().await;
    let id = ObjectId(id);
    let before = state.store.get(&redirect_type(), id).await?;
    check_against_other_redirects(&valid, &table(state).await?, Some(id))?;
    state
        .store
        .update(&redirect_type(), id, fields_of(&valid))
        .await
        .map_err(unique_to_conflict)?;
    if let Err(clash) = check_no_content_at(state, &valid.from).await {
        state
            .store
            .update(&redirect_type(), id, restorable_fields(&before))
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
    state.store.delete(&redirect_type(), id).await?;
    Ok(())
}

/// The field rules ([`ferropress_core::redirects`]), each failure a 400 naming its field.
fn validate(input: &RedirectInput) -> Result<Valid, AdminError> {
    Ok(Valid {
        from: redirects::validate_source(&input.from_path)?,
        to: redirects::parse_destination(&input.to_path)?,
        status: redirects::validate_status(input.status_code)?,
    })
}

/// Refuse a source the site itself answers before the redirect table, or that content
/// uses (see the module docs for why each wins).
async fn check_source_is_free_of_the_site(state: &AppState, from: &str) -> Result<(), AdminError> {
    if crate::route_paths::is_routed(from) {
        return Err(AdminError::BadRequest(
            "the site answers this path itself (feeds, sitemap, media or the admin), \
             so a redirect from it would never be used"
                .to_owned(),
        ))
        .on_field(FROM_FIELD);
    }
    if crate::path_is_front_or_archive_owned(&state.taxonomies, from) {
        return Err(AdminError::Conflict(
            "the home page's listing or a category/tag archive is at this path, \
             and it is shown instead of any redirect"
                .to_owned(),
        ))
        .on_field(FROM_FIELD);
    }
    check_no_content_at(state, from).await
}

/// Refuse a source a post or page (in any status) uses.
async fn check_no_content_at(state: &AppState, from: &str) -> Result<(), AdminError> {
    let key = from.trim_start_matches('/');
    if occupants_of(state, key).await?.is_empty() {
        Ok(())
    } else {
        Err(AdminError::Conflict(
            "a post or page (published or not) uses this path, and it would be hidden; \
             change its slug first"
                .to_owned(),
        ))
        .on_field(FROM_FIELD)
    }
}

/// Refuse a source another redirect (not `except`) already starts from, and a redirect
/// that would loop through the others.
fn check_against_other_redirects(
    valid: &Valid,
    table: &[TableRow],
    except: Option<ObjectId>,
) -> Result<(), AdminError> {
    let others = || table.iter().filter(|row| Some(row.id) != except);
    if others().any(|row| row.key == valid.from) {
        return Err(AdminError::Conflict(
            "a redirect from this path already exists; edit that one instead".to_owned(),
        ))
        .on_field(FROM_FIELD);
    }
    let chains: HashMap<String, Destination> = others()
        .map(|row| (row.key.clone(), row.to.clone()))
        .collect();
    redirects::check_no_loop(&valid.from, &valid.to, &chains)?;
    Ok(())
}

/// Every stored redirect, keyed as the serve table keys it.
async fn table(state: &AppState) -> Result<Vec<TableRow>, AdminError> {
    Ok(state
        .store
        .scan(&redirect_type())
        .await?
        .iter()
        .filter_map(|row| {
            let from = str_field(row, "from_path")?;
            let to = str_field(row, "to_path")?;
            Some(TableRow {
                id: row.id,
                key: lookup_key(&from),
                to: Destination::from_stored(&to),
            })
        })
        .collect())
}

/// The stored fields of a valid input.
fn fields_of(valid: &Valid) -> FieldMap {
    let mut fields = FieldMap::new();
    fields.insert("from_path".to_owned(), Value::String(valid.from.clone()));
    fields.insert("to_path".to_owned(), Value::String(valid.to.stored()));
    fields.insert("status_code".to_owned(), Value::U32(valid.status));
    fields
}

/// The three fields of `before`, to undo an update with.
fn restorable_fields(before: &Object) -> FieldMap {
    ["from_path", "to_path", "status_code"]
        .into_iter()
        .filter_map(|f| Some((f.to_owned(), before.get(f)?.clone())))
        .collect()
}

/// A stored row as the API shows it.
fn row_of(row: &Object) -> RedirectRow {
    RedirectRow {
        id: row.id.0,
        from_path: str_field(row, "from_path").unwrap_or_default(),
        to_path: str_field(row, "to_path").unwrap_or_default(),
        status_code: match row.get("status_code") {
            Some(Value::U32(code)) => *code,
            _ => DEFAULT_REDIRECT_STATUS,
        },
    }
}

/// A `from_path` uniqueness failure the pre-check missed (a write outside this server, or
/// a moved page's automatic redirect landing in between) is still a 409 on the field.
fn unique_to_conflict(err: CoreError) -> AdminError {
    match err {
        CoreError::UniqueViolation { .. } => AdminError::Conflict(
            "a redirect from this path already exists; edit that one instead".to_owned(),
        )
        .on_field(FROM_FIELD),
        other => other.into(),
    }
}

fn redirect_type() -> TypeName {
    TypeName::from(REDIRECT_TYPE)
}
