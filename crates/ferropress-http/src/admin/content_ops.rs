//! Cross-cutting content operations shared by the Post and Page admin handlers.
//!
//! These enforce the invariants a nested-permalink model needs to stay correct across BOTH
//! entities, so posts and pages can't disagree:
//!   * [`validate_slug`] — a slug must be a single flat path segment (the resolver splits a
//!     request path on `/`).
//!   * [`occupants_of`] — the cross-entity permalink namespace: a value must not be held as a
//!     Post `slug` AND a Page `path` at once (else one entity is unreachable and they share a
//!     cache blob).
//!   * [`record_move`] — when a permalink MOVES (a rename/re-parent), evict the stale cache
//!     blob at the old path and record a 301 old→new (with chain-collapse + shadow-guard) so
//!     the old URL forwards instead of 404ing. This is the write half of the redirect
//!     subsystem whose serve half lives in `ferropress-serve::redirects`. Its redirect half,
//!     [`move_redirects`], is what a term-archive move does too, for a whole batch of URLs
//!     around one table scan (the Terms service's `archive_urls::record`), reusing its steps.
//!   * [`retire_redirects_at`] — the shadow-guard on create: a live page taking a path drops
//!     any AUTOMATIC redirect FROM that path so a stale 301 can't mask it.
//!   * [`ensure_no_manual_redirect_at`] — the other half: content can't take a path an
//!     administrator's (MANUAL) redirect starts from, or a site file's path. Checked before the write, under
//!     [`AppState::redirect_lock`], which the caller holds from that check until its
//!     redirect bookkeeping is done (see `admin::redirects::service`).

use ferropress_core::id_fence::{delete_all_retiring_ids, delete_retiring_id};
use ferropress_core::query::{Compare, FilterSpec};
use ferropress_core::redirects::{
    Destination, MANUAL_FIELD, RedirectOrigin, StoredPaths, normalize_path, path_from_decoded,
};
use ferropress_core::value::{Object, ObjectId, TypeName, Value};
use ferropress_core::{PAGE_TYPE, POST_TYPE, REDIRECT_TYPE};
use ferropress_serve::cache_key;

use super::AdminError;
use crate::AppState;

/// The default redirect status a move records — a permanent move.
const REDIRECT_STATUS: u32 = 301;

/// Path bases the PUBLIC URL grammar reserves, which top-level content must not
/// occupy: `page` is the home-pagination base (`/page/N` — a Page rooted at `page`
/// would collide with it in both routing and, worse, the listing cache namespace)
/// and `feed` is reserved beside the `/feed.xml`/`/feed.atom` routes for future
/// feed surfaces. `robots.txt` and `sitemap.xml` are the exact paths of those public routes
/// (registered before the page fallback, so content there would be unreachable), as is every
/// `sitemap-{n}.xml` sitemap-part path ([`crate::seo::is_sitemap_part`]). `mcp` is the MCP
/// endpoint ([`crate::route_paths::MCP_ENDPOINT`]). Terms reserve the same tokens at EVERY level (see
/// `terms::fields::RESERVED_TERM_SLUGS`) because the archive grammar strips a trailing
/// `/page/{N}` anywhere; content paths only ever collide at the ROOT.
const RESERVED_TOP_LEVEL_SLUGS: &[&str] = &["page", "feed", "robots.txt", "sitemap.xml", "mcp"];

/// Whole public paths a page may not take: the comments feed's (served by the page fallback
/// ahead of content, see [`ferropress_serve::feed_route`]). Only these exact paths — a page
/// called `comments` is fine.
const RESERVED_PATHS: &[&str] = &["comments/feed", "comments/feed/atom"];

/// Reject a page path that is one of the [`RESERVED_PATHS`]. Checked on every path a page
/// create or move produces — the page's own and each descendant's — since a parent's rename
/// can carry a child onto one.
pub(super) fn ensure_unreserved_path(path_key: &str) -> Result<(), AdminError> {
    if RESERVED_PATHS.contains(&path_key) {
        return Err(AdminError::BadRequest(format!(
            "the path {path_key:?} is reserved (the comments feed)"
        )));
    }
    Ok(())
}

/// Reject a public path whose ROOT segment is a reserved URL base. `path_key` is a
/// trimmed path key (a Post slug, or a Page's full materialized path) — only its
/// first segment is checked, so a nested `about/page` stays legal.
pub(super) fn ensure_unreserved_root(path_key: &str) -> Result<(), AdminError> {
    let first = path_key.split('/').next().unwrap_or(path_key);
    if RESERVED_TOP_LEVEL_SLUGS.contains(&first) || crate::seo::is_sitemap_part(first) {
        return Err(AdminError::BadRequest(format!(
            "the slug {first:?} is reserved (pagination / feeds / search-engine files / MCP)"
        )));
    }
    Ok(())
}

/// Validate + normalize a slug so it is exactly ONE flat path segment. The nested-permalink
/// resolver splits a request path on `/` and keys a page on its full materialized `path`, so a
/// slug carrying a `/` would forge hierarchy and collide; whitespace/control chars and the
/// `.`/`..` traversal tokens are rejected too. Returns the trimmed slug on success.
pub(super) fn validate_slug(slug: &str) -> Result<String, AdminError> {
    let s = slug.trim();
    if s.is_empty() {
        return Err(AdminError::BadRequest("slug must not be empty".to_owned()));
    }
    if s == "." || s == ".." {
        return Err(AdminError::BadRequest(format!(
            "slug {s:?} is not a valid path segment"
        )));
    }
    if s.contains('/') || s.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(AdminError::BadRequest(format!(
            "slug {s:?} must be a single segment with no slash or whitespace"
        )));
    }
    Ok(s.to_owned())
}

/// The slug a post or page is saved under: the client's own slug when it sent one,
/// else one DERIVED from the title — WordPress's `sanitize_title` fallback, so an API
/// client that sends only a title gets the same permalink the editor would show. The
/// derivation is the shared [`ferropress_core::slugify`] that term, menu and media
/// slugs use, never a second implementation. Either way the result is then held to
/// [`validate_slug`]. A title with nothing slug-worthy in it (empty, all punctuation,
/// symbols or emoji) cannot name a slug, which is a 400 asking for one. A derived slug
/// that is already taken is NOT renamed (no `-2` suffix): the caller's 409 names it.
///
/// This holds on every save, published or not: a blank slug on a save of a published
/// entry re-derives its permalink from the current title (as WordPress does when the
/// slug field is cleared). The editor only sends a blank slug when the author cleared
/// the field; once published it no longer follows the title.
pub(super) fn resolve_slug(slug: &str, title: &str) -> Result<String, AdminError> {
    if !slug.trim().is_empty() {
        return validate_slug(slug);
    }
    let derived = ferropress_core::slugify(title).ok_or_else(|| {
        AdminError::BadRequest(
            "the slug is empty and can't be made from the title: enter a slug".to_owned(),
        )
    })?;
    validate_slug(&derived)
}

/// The longest excerpt, in characters. An excerpt is a summary for listings, feeds and
/// search results; this is several times what any of them shows, and keeps a mistaken
/// paste of a whole body out.
pub(super) const EXCERPT_MAX_CHARS: usize = 1000;

/// Validate a hand-written excerpt: surrounding whitespace trimmed, at most
/// [`EXCERPT_MAX_CHARS`] characters. Empty is valid (no excerpt).
pub(super) fn validate_excerpt(excerpt: &str) -> Result<String, AdminError> {
    let trimmed = excerpt.trim();
    let n = trimmed.chars().count();
    if n > EXCERPT_MAX_CHARS {
        return Err(AdminError::BadRequest(format!(
            "the excerpt is {n} characters; keep it to {EXCERPT_MAX_CHARS}"
        )));
    }
    Ok(trimmed.to_owned())
}

/// The root-relative public address of a post (keyed by its `slug`) or a page (by its
/// `path`), by the same rule the site serves and links them with
/// ([`ferropress_serve::content_index::href_from_fields`]). `/` for an empty key, which
/// no saved entry has.
pub(super) fn permalink(type_name: &str, key: &str) -> String {
    ferropress_serve::content_index::href_from_fields(type_name, |_| Some(key.to_owned()))
        .unwrap_or_else(|| "/".to_owned())
}

/// Every `(type, id)` currently occupying `value` in the public permalink namespace — a Post by
/// `slug` OR a Page by `path`. All statuses are considered (a draft that later publishes would
/// collide), matching the established Post `slug_taken` discipline. The caller excludes its own
/// id(s) and treats any remaining occupant as a 409 collision.
pub(super) async fn occupants_of(
    state: &AppState,
    value: &str,
) -> Result<Vec<(&'static str, ObjectId)>, AdminError> {
    let mut hits = Vec::new();
    for (type_name, field) in [(POST_TYPE, "slug"), (PAGE_TYPE, "path")] {
        let rows = state
            .store
            .filter(FilterSpec {
                type_name: TypeName::from(type_name),
                field: field.to_owned(),
                op: Compare::Eq,
                value: Value::String(value.to_owned()),
                // A handful is plenty to detect a collision + skip the caller's own id(s).
                limit: Some(4),
            })
            .await?;
        for o in rows {
            hits.push((type_name, o.id));
        }
    }
    Ok(hits)
}

/// Reject `value` (a Post slug or a Page path) when it is already held in the permalink
/// namespace by anything OTHER than an id in `exclude`. `exclude` covers the caller's own row
/// AND — for a page re-parent/rename cascade — every member of the moving subtree, so a subtree
/// can move without colliding with itself.
pub(super) async fn is_taken(
    state: &AppState,
    value: &str,
    exclude: &[ObjectId],
) -> Result<bool, AdminError> {
    Ok(occupants_of(state, value)
        .await?
        .into_iter()
        .any(|(_, id)| !exclude.contains(&id)))
}

/// The 409 for `value` already held in the permalink namespace by something other than
/// `exclude`. `what` names the field the request set (`"slug"` or `"path"`). A post or page
/// in the trash keeps its slug (so a restore never renames it), and the message says so:
/// otherwise the author is told the slug is taken by something no list shows them.
pub(super) async fn in_use(
    state: &AppState,
    what: &str,
    value: &str,
    exclude: &[ObjectId],
) -> Result<AdminError, AdminError> {
    let mut in_trash = None;
    for (type_name, id) in occupants_of(state, value).await? {
        if exclude.contains(&id) {
            continue;
        }
        let holder = state.store.get(&TypeName::from(type_name), id).await?;
        if super::trash::status_of(&holder) != ferropress_core::status::Status::Trashed {
            return Ok(AdminError::Conflict(format!(
                "the {what} {value:?} is already in use"
            )));
        }
        in_trash = Some(if type_name == PAGE_TYPE {
            "page"
        } else {
            "post"
        });
    }
    Ok(AdminError::Conflict(match in_trash {
        Some(noun) => format!(
            "the {what} {value:?} belongs to a {noun} in the trash: restore it, or delete it permanently, to use it here"
        ),
        None => format!("the {what} {value:?} is already in use"),
    }))
}

/// Bookkeeping when a permalink MOVES from `old_key` to `new_key` (trimmed path keys, e.g.
/// `about/team`). Order is load-bearing: the caller must have ALREADY refused a new path a
/// manual redirect starts from ([`ensure_no_manual_redirect_at`], under
/// [`AppState::redirect_lock`], still held) and written the new `path` scalar (so
/// `resolve(old)` yields nothing) before calling this, then:
///   1. evict the stale cache blob at the old path (best-effort — a fault just means a stale
///      blob lingers until the next reshaping change, and the 301 below forwards regardless);
///   2. the redirect bookkeeping of [`move_redirects`]: drop automatic redirects from the new
///      path, repoint redirects to the old path, record `old→new`.
///
/// A no-op when the path did not actually change.
pub(super) async fn record_move(
    state: &AppState,
    old_key: &str,
    new_key: &str,
) -> Result<(), AdminError> {
    if old_key == new_key {
        return Ok(());
    }
    let old_abs = format!("/{old_key}");
    let new_abs = format!("/{new_key}");

    // 1. Evict the stale cache entry at the old path (best-effort). Versioned, never a plain
    //    delete: a delete could remove the regen loop's tombstone for this move if that
    //    landed first, and let a render of the old path back in.
    if let Err(e) = state.cache.evict_now(&cache_key(&old_abs)).await {
        tracing::warn!(path = %old_abs, error = %e, "evicting the moved page's old cache blob failed");
    }

    // A live term archive (or the front page) owns a path by the live taxonomy set: content
    // never changes which paths an archive owns.
    let archive_owned = |path: &str| crate::path_is_front_or_archive_owned(&state.taxonomies, path);
    move_redirects(state, &old_abs, &new_abs, &archive_owned).await
}

/// The redirect bookkeeping when a public URL MOVES from `old_abs` to `new_abs` (absolute,
/// decoded paths), for content moves ([`record_move`]); term-archive moves take the same steps
/// for a batch of URLs at once (the Terms service). The caller holds
/// [`AppState::redirect_lock`] and has already written the
/// move, then:
///   1. shadow-guard — drop any automatic redirect FROM the new path (it is live now). The
///      caller refused the move if a manual one starts there
///      ([`ensure_no_manual_redirect_for`]);
///   2. chain-collapse — any redirect pointing TO the old path now points TO the new one
///      (`X→old` becomes `X→new`, keeping any `?query`/`#fragment` on it), so a chain never
///      forms. This includes MANUAL redirects: an administrator's redirect to a page keeps
///      following that page when it moves, and stays manual;
///   3. upsert the automatic redirect `old→new` (its create/update rides the feed → the live
///      table) — unless `archive_owned(old_abs)`: a live term archive or the front page
///      owns that path after the move, and must never be shadowed by a redirect. The caller
///      says which archives are live after its write, since the live taxonomy set only
///      catches up with a term write once the regen loop has seen it.
///
/// A no-op when the path did not actually change.
async fn move_redirects(
    state: &AppState,
    old_abs: &str,
    new_abs: &str,
    archive_owned: &(dyn Fn(&str) -> bool + Sync),
) -> Result<(), AdminError> {
    if old_abs == new_abs {
        return Ok(());
    }

    // 1. Shadow-guard: the new path is live → it must not be a redirect SOURCE. (A manual one
    //    was refused before the write, so only automatic rows are left there.)
    retire_auto_redirects_from(state, new_abs).await?;

    // 2. Chain-collapse: repoint any `X→old` to `X→new` (and drop a would-be self-redirect).
    //    Matched on the destination's PATH, so `X→/old?x=1#top` becomes `X→/new?x=1#top`.
    //    Redirect paths are compared in their escaped form (`ferropress_core::redirects`).
    let new_escaped = path_from_decoded(new_abs);
    for (id, repointed) in redirects_pointing_to(state, old_abs, new_abs).await? {
        if repointed.from == new_escaped {
            // `new→old` would become `new→new`; new is live, so just retire it. (It is an
            // automatic row: a manual one from `new` was refused before the write.)
            delete_retiring_id(state.store.as_ref(), &TypeName::from(REDIRECT_TYPE), id).await?;
        } else {
            // Both paths and their form, so a row written before the escaped form is
            // rewritten whole rather than left half in each.
            state
                .store
                .update(&TypeName::from(REDIRECT_TYPE), id, repointed.fields())
                .await?;
        }
    }

    // 3. Upsert `old→new` (from_path is @unique).
    upsert_redirect(state, old_abs, new_abs, archive_owned).await?;
    Ok(())
}

/// Drop any AUTOMATIC redirect whose `from_path` equals `path_abs` — the shadow-guard so a
/// live page at `path_abs` is never masked by a stale 301. Used by [`record_move`] (the new
/// path) and by a create at a previously-redirected path. The caller has already refused the
/// path if a manual redirect starts there ([`ensure_no_manual_redirect_at`]).
pub(super) async fn retire_redirects_at(
    state: &AppState,
    path_key: &str,
) -> Result<(), AdminError> {
    retire_auto_redirects_from(state, &format!("/{path_key}")).await
}

/// Refuse a post or page path (a trimmed path key, as stored) that an administrator's
/// manual redirect starts from: a 409 naming the redirect and saying an administrator must
/// delete it first. Content never deletes a manual redirect (only automatic ones, which
/// [`retire_redirects_at`] retires), and a user who can't manage redirects can't remove one
/// by creating a draft at its path. The caller names the field (`slug` or `parent`) and
/// holds [`AppState::redirect_lock`] from this check until its write and bookkeeping are
/// done, so a redirect created meanwhile can't slip in between.
pub(super) async fn ensure_no_manual_redirect_at(
    state: &AppState,
    path_key: &str,
) -> Result<(), AdminError> {
    ensure_no_manual_redirect_for(state, path_key, "a post or page").await
}

/// [`ensure_no_manual_redirect_at`] for any public URL a write is about to take, `what`
/// naming what would use it in the 409 (`"a post or page"`, `"a category or tag archive"`).
/// Same lock discipline: the caller holds [`AppState::redirect_lock`] until its write and
/// redirect bookkeeping are done.
///
/// It refuses a path a site file is served at too (409), so every post, page and term write
/// that runs it can't take a site file's path ([`super::site_files::claims`]); a site file
/// checks its own path against the other site files itself.
pub(super) async fn ensure_no_manual_redirect_for(
    state: &AppState,
    path_key: &str,
    what: &str,
) -> Result<(), AdminError> {
    if what != super::site_files::claims::A_SITE_FILE {
        super::site_files::claims::ensure_free_for_content(state, path_key).await?;
    }
    let from_abs = format!("/{path_key}");
    match redirects_from(state, &from_abs)
        .await?
        .into_iter()
        .find(|row| RedirectOrigin::of_row(row).is_manual())
    {
        None => Ok(()),
        Some(row) => {
            let (from, to) = match StoredPaths::of_row(&row) {
                Some(paths) => (paths.from, paths.to.stored()),
                None => (path_from_decoded(&from_abs), String::new()),
            };
            Err(manual_redirect_conflict(&from, &to, what))
        }
    }
}

/// The 409 for a write that would take the path an administrator's (manual) redirect
/// `from → to` starts from, `what` naming what would use it.
pub(super) fn manual_redirect_conflict(from: &str, to: &str, what: &str) -> AdminError {
    AdminError::Conflict(format!(
        "the redirect from {from:?} to {to:?} uses this path; an administrator \
         added it, so an administrator must delete it (under Redirects) before \
         {what} can use this path"
    ))
}

/// Every `Redirect` from the content path `from_abs` (decoded, as content paths are stored).
/// `from_path` is `@unique`, so at most one — but we tolerate legacy duplicates. A row stores
/// its source in the escaped form, or (a row from before that form) as the decoded path, so
/// both spellings are looked up when they differ, and each hit is kept only if it reads as
/// this path in its own form.
async fn redirects_from(state: &AppState, from_abs: &str) -> Result<Vec<Object>, AdminError> {
    let escaped = path_from_decoded(from_abs);
    let decoded = normalize_path(from_abs);
    let mut spellings = vec![escaped.clone()];
    if decoded != escaped {
        spellings.push(decoded);
    }
    let mut out: Vec<Object> = Vec::new();
    for spelling in spellings {
        let hits = state
            .store
            .filter(FilterSpec {
                type_name: TypeName::from(REDIRECT_TYPE),
                field: "from_path".to_owned(),
                op: Compare::Eq,
                value: Value::String(spelling),
                limit: Some(8),
            })
            .await?;
        for row in hits {
            let this_path = StoredPaths::of_row(&row).is_some_and(|p| p.from == escaped);
            if this_path && !out.iter().any(|o| o.id == row.id) {
                out.push(row);
            }
        }
    }
    Ok(out)
}

/// Delete every AUTOMATIC `Redirect` whose `from_path` == `from_abs`. A manual one is never
/// deleted by a content write. Their ids are retired, never reused
/// (`ferropress_core::id_fence`): the admin's Redirects list and MCP show them.
pub(super) async fn retire_auto_redirects_from(
    state: &AppState,
    from_abs: &str,
) -> Result<(), AdminError> {
    let automatic: Vec<ObjectId> = redirects_from(state, from_abs)
        .await?
        .iter()
        .filter(|o| !RedirectOrigin::of_row(o).is_manual())
        .map(|o| o.id)
        .collect();
    delete_all_retiring_ids(
        state.store.as_ref(),
        &TypeName::from(REDIRECT_TYPE),
        &automatic,
    )
    .await?;
    Ok(())
}

/// `(id, repointed paths)` of every redirect whose destination's local path is the content
/// path `old_abs` (decoded; whatever `?query`/`#fragment` follows it), with that path moved
/// to `new_abs`. Paths are compared in the escaped form ([`StoredPaths::of_row`], whichever
/// form the row was written in), so `/old/` and `/old?x=1` match and `/older` or an off-site
/// URL doesn't. `to_path` is unindexed, so this scans the (low-volume) redirect table.
async fn redirects_pointing_to(
    state: &AppState,
    old_abs: &str,
    new_abs: &str,
) -> Result<Vec<(ObjectId, StoredPaths)>, AdminError> {
    let (old, new) = (path_from_decoded(old_abs), path_from_decoded(new_abs));
    let mut out = Vec::new();
    for o in state.store.scan(&TypeName::from(REDIRECT_TYPE)).await? {
        let Some(paths) = StoredPaths::of_row(&o) else {
            continue;
        };
        if let Some(to) = paths.to.repointed(&old, &new) {
            out.push((
                o.id,
                StoredPaths {
                    from: paths.from,
                    to,
                },
            ));
        }
    }
    Ok(out)
}

/// Create or update the automatic redirect `from_abs → to_abs` (301; both content paths,
/// decoded, stored in the escaped form). A self-redirect is never written, and neither is a
/// manual row at `from_abs` overwritten: that is an administrator's, and theirs to change.
pub(super) async fn upsert_redirect(
    state: &AppState,
    from_abs: &str,
    to_abs: &str,
    archive_owned: &(dyn Fn(&str) -> bool + Sync),
) -> Result<(), AdminError> {
    if from_abs == to_abs {
        return Ok(());
    }
    // Shadow-guard, term-archive flavor: a live archive (or the front page) OWNS `from_abs`
    // — INCLUDING a paginated `/page/{n}` path, not just the archive's bare page-1 path — so
    // never record a redirect FROM it (the archive must win over a 301, matching the live-page
    // shadow-guard `retire_redirects_at` already enforces). Checked here — the one place a
    // redirect is actually written — rather than at every `record_move` call site. Which
    // paths are owned is the caller's to say ([`move_redirects`]).
    if archive_owned(from_abs) {
        tracing::debug!(
            from = %from_abs,
            "skipping a redirect record — a live term archive owns this path"
        );
        return Ok(());
    }
    let paths = StoredPaths {
        from: path_from_decoded(from_abs),
        to: Destination::Local {
            path: path_from_decoded(to_abs),
            suffix: String::new(),
        },
    };
    let existing = redirects_from(state, from_abs).await?;
    if let Some(o) = existing.into_iter().next() {
        if RedirectOrigin::of_row(&o).is_manual() {
            tracing::debug!(
                from = %from_abs,
                "keeping an administrator's redirect from a path content moved away from"
            );
            return Ok(());
        }
        let mut patch = paths.fields();
        patch.insert("status_code".to_owned(), Value::U32(REDIRECT_STATUS));
        state
            .store
            .update(&TypeName::from(REDIRECT_TYPE), o.id, patch)
            .await?;
    } else {
        let mut fields = paths.fields();
        fields.insert("status_code".to_owned(), Value::U32(REDIRECT_STATUS));
        fields.insert(MANUAL_FIELD.to_owned(), RedirectOrigin::Auto.stored());
        state
            .store
            .create(&TypeName::from(REDIRECT_TYPE), fields)
            .await?;
    }
    Ok(())
}
