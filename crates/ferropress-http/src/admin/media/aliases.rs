//! A media item's legacy URL aliases: the old paths it used to be served at, each
//! answered with a `301` to its current URL. What an alias is, the form its path is
//! stored in and where it sits in the serving order are in
//! [`ferropress_core::media_aliases`]; this is the write side the admin API and MCP share.
//!
//! An item's aliases are set as a whole: the caller sends every path the item should
//! have, and the stored rows are made to match in ONE store transaction (rows for paths
//! no longer wanted deleted, rows for new paths created and linked), so a reader never
//! sees half a set. A path is refused when:
//!
//! * **it isn't a valid path** ([`validate_alias_set`]): 400 naming it;
//! * **the site answers it itself** (feeds, sitemap, `/media/…`, the admin, the APIs): it
//!   could never be served as an alias. 400;
//! * **the front page or a term archive, a redirect row, a post or page, or a site file
//!   holds it**: each
//!   is served first, so the alias would never be. 409;
//! * **another media item already has it** (`path` is `@unique`): 409 naming that item.
//!
//! Aliases are public redirects, so setting them needs `ManageRedirects` as well as the
//! right to manage the item (checked by the service before it calls in here).
//!
//! Only paths new to the item are checked against the site: a path the item already has
//! stays when the set is saved again, even if content has since taken it (serving order
//! keeps it dormant, and dropping it would surprise whoever re-saves the list).

use std::collections::{BTreeSet, HashMap};

use ferropress_core::error::CoreError;
use ferropress_core::media_aliases::{ALIAS_TAKEN, ALIASES_FIELD, validate_alias_set};
use ferropress_core::query::{Compare, Edge, FilterSpec};
use ferropress_core::redirects::{self, StoredPaths};
use ferropress_core::txn::{Conflict, Guard, GuardValue, Transaction};
use ferropress_core::value::{FieldMap, ObjectId, TypeName, Value};
use ferropress_core::{MEDIA_ALIAS_TYPE, MEDIA_TYPE, REDIRECT_TYPE};

use super::super::AdminError;
use super::super::content_ops::occupants_of;
use crate::AppState;
use crate::fields::str_field;

/// How many times a save is retried when another save of the same item's aliases commits
/// between its read and its write.
const MAX_ATTEMPTS: usize = 3;

/// The aliases of media item `media`, sorted. Read through `Media.aliases`, the reverse
/// index of each alias row's `media` link: never a scan.
pub(crate) async fn aliases_of(
    state: &AppState,
    media: ObjectId,
) -> Result<Vec<String>, AdminError> {
    Ok(stored_aliases(state, media)
        .await?
        .into_keys()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect())
}

/// Check the paths a caller typed for item `media` (`None` for one not stored yet): each
/// valid, and none held by the site itself, by something served before aliases or by
/// another item, unless `current` (the item's own) has it already. Returns the set in its
/// stored form, sorted. A clash that lands after this check is caught by the write.
pub(crate) async fn check_paths(
    state: &AppState,
    media: Option<ObjectId>,
    raw: &[String],
    current: &HashMap<String, ObjectId>,
) -> Result<Vec<String>, AdminError> {
    let wanted = validate_alias_set(raw)?;
    let new: Vec<String> = wanted
        .iter()
        .filter(|p| !current.contains_key(*p))
        .cloned()
        .collect();
    for path in &new {
        check_free_of_the_site(state, path).await?;
    }
    if let Some(refusal) = held_elsewhere(state, media, &new).await? {
        return Err(refusal);
    }
    Ok(wanted)
}

/// Make media item `media`'s aliases exactly `raw` (see the module docs). The caller has
/// already checked that it may manage the item.
pub(crate) async fn replace(
    state: &AppState,
    media: ObjectId,
    raw: &[String],
) -> Result<(), AdminError> {
    let mut attempt = 0;
    loop {
        attempt += 1;
        let current = stored_aliases(state, media).await?;
        let wanted = check_paths(state, Some(media), raw, &current).await?;
        let mut txn = Transaction::new();
        let wanted_set: BTreeSet<&str> = wanted.iter().map(String::as_str).collect();
        for (path, id) in &current {
            if !wanted_set.contains(path.as_str()) {
                // Guarded on the path, so a row another save already replaced fails this
                // save (and it is retried) rather than deleting what that save wrote.
                txn.delete_if(
                    MEDIA_ALIAS_TYPE,
                    *id,
                    Guard::field_eq("path", GuardValue::String(path.clone())),
                );
            }
        }
        let mut added = Vec::new();
        for path in wanted.iter().filter(|p| !current.contains_key(*p)) {
            let mut fields = FieldMap::new();
            fields.insert("path".to_owned(), Value::String(path.clone()));
            let row = txn.create_row(MEDIA_ALIAS_TYPE, fields);
            txn.link(MEDIA_ALIAS_TYPE, row, "media", media);
            added.push(path.clone());
        }
        if txn.is_empty() {
            return Ok(());
        }
        match state.store.transaction(txn).await {
            Ok(_) => return Ok(()),
            Err(CoreError::Conflict(Conflict::Unique { .. })) => {
                // Name the path someone else has; if no other item holds any of them, the
                // clash was with a concurrent save of this same item: read again.
                if let Some(refusal) = held_elsewhere(state, Some(media), &added).await? {
                    return Err(refusal);
                }
            }
            Err(CoreError::Conflict(Conflict::Guard { .. })) => {}
            Err(other) => return Err(other.into()),
        }
        if attempt == MAX_ATTEMPTS {
            return Err(AdminError::Conflict(
                "this media item's old paths were changed at the same time; try again".to_owned(),
            )
            .on_field(ALIASES_FIELD));
        }
    }
}

/// The item's alias rows, by path (stored form).
async fn stored_aliases(
    state: &AppState,
    media: ObjectId,
) -> Result<HashMap<String, ObjectId>, AdminError> {
    let edge = Edge {
        type_name: TypeName::from(MEDIA_TYPE),
        id: media,
        field: "aliases".to_owned(),
    };
    let ids: Vec<ObjectId> = state
        .store
        .get_links(&edge)
        .await?
        .into_iter()
        .map(|(id, _)| id)
        .collect();
    Ok(state
        .store
        .get_many(&TypeName::from(MEDIA_ALIAS_TYPE), &ids)
        .await?
        .iter()
        .filter_map(|row| Some((str_field(row, "path")?, row.id)))
        .collect())
}

/// The refusal for the first of `paths` an item other than `media` holds, if any.
async fn held_elsewhere(
    state: &AppState,
    media: Option<ObjectId>,
    paths: &[String],
) -> Result<Option<AdminError>, AdminError> {
    for path in paths {
        if let Some(holder) = holder_of(state, path).await?
            && Some(holder) != media
        {
            return Ok(Some(
                AdminError::Conflict(format!("{path}: {ALIAS_TAKEN} (media {})", holder.0))
                    .on_field(ALIASES_FIELD),
            ));
        }
    }
    Ok(None)
}

/// The media item alias `path` (stored form) names, if any row has it.
async fn holder_of(state: &AppState, path: &str) -> Result<Option<ObjectId>, AdminError> {
    let alias_type = TypeName::from(MEDIA_ALIAS_TYPE);
    let rows = state
        .store
        .filter(FilterSpec {
            type_name: alias_type.clone(),
            field: "path".to_owned(),
            op: Compare::Eq,
            value: Value::String(path.to_owned()),
            limit: Some(1),
        })
        .await?;
    let Some(row) = rows.first() else {
        return Ok(None);
    };
    let edge = Edge {
        type_name: alias_type,
        id: row.id,
        field: "media".to_owned(),
    };
    Ok(state
        .store
        .get_links(&edge)
        .await?
        .first()
        .map(|(id, _)| *id))
}

/// Refuse a new alias (stored form) something served before aliases already holds, or that
/// the site answers itself. Routes and content are keyed by the decoded path.
async fn check_free_of_the_site(state: &AppState, path: &str) -> Result<(), AdminError> {
    let decoded = StoredPaths::decoded_from(path);
    if crate::route_paths::is_routed(&decoded) {
        return Err(AdminError::BadRequest(format!(
            "{path}: the site answers this path itself (feeds, sitemap, media or the admin), \
             so it can't be an old media path"
        ))
        .on_field(ALIASES_FIELD));
    }
    let shadowed_by = if crate::path_is_front_or_archive_owned(&state.taxonomies, &decoded) {
        Some("the home page's listing or a category/tag archive")
    } else if crate::posts_listing_owns(state, &decoded) {
        Some("the posts page's listing")
    } else if redirect_from(state, path, &decoded).await? {
        Some("a redirect")
    } else if !occupants_of(state, decoded.trim_start_matches('/'))
        .await?
        .is_empty()
    {
        Some("a post or page (published or not)")
    } else if crate::admin::site_files::claims::site_file_at(state, &decoded)
        .await?
        .is_some()
    {
        Some("a site file")
    } else if ferropress_serve::is_date_archive(
        &state.store,
        &state.content_index.current(),
        &state.settings.current(),
        ferropress_serve::slug_from_path(&decoded),
    )
    .await?
    {
        Some("a date archive")
    } else {
        None
    };
    match shadowed_by {
        Some(what) => Err(AdminError::Conflict(format!(
            "{path}: {what} is at this path and is shown instead of the media item"
        ))
        .on_field(ALIASES_FIELD)),
        None => Ok(()),
    }
}

/// Whether a `Redirect` row starts from `path`: in the escaped form, or (a row from before
/// that form) its decoded text.
async fn redirect_from(state: &AppState, path: &str, decoded: &str) -> Result<bool, AdminError> {
    for (form, escaped) in [(path, true), (decoded, false)] {
        let rows = state
            .store
            .filter(FilterSpec {
                type_name: TypeName::from(REDIRECT_TYPE),
                field: "from_path".to_owned(),
                op: Compare::Eq,
                value: Value::String(form.to_owned()),
                limit: Some(4),
            })
            .await?;
        // A row's text means `path` only when read in the form the row says it is in.
        if rows.iter().any(|row| redirects::is_escaped(row) == escaped) {
            return Ok(true);
        }
    }
    Ok(false)
}
