//! A term archive's public URLs and the redirects at them: when a term is created at a
//! path, and when its slug or parent changes, for the term and every descendant whose path
//! holds it.
//!
//! A term archive answers at its path (`/category/fiction`), at its later pages
//! (`…/page/{n}`, `n >= 2`), and at its two feeds (`…/feed`, `…/feed/atom`). As for a post
//! or page:
//!
//! * a write that would put an archive at a URL an administrator's (manual) redirect
//!   starts from is refused, so a redirect and a live archive never share a URL (the
//!   archive would hide it, and content never deletes an administrator's redirect);
//! * an automatic redirect from such a URL is retired when the archive takes it, so a
//!   stale redirect can't mask it (and the public site's page carry,
//!   `ferropress_serve::RedirectMap::lookup_archive_page`, can't send a page past the new
//!   archive's last one somewhere else).
//!
//! A move also records, as a post or page move does (`content_ops::move_redirects`, done here
//! for a whole batch around one table scan), an automatic 301 from the old archive path and from
//! each feed path to the new one, and repoints every redirect that pointed at an old
//! archive URL, a later page's included. The later pages need no row each: the public site
//! sends `{old}/page/{n}` to the same page of the archive `{old}` redirects to, whatever
//! the page count is then.
//!
//! The caller holds [`AppState::redirect_lock`] from the manual-redirect check until the
//! redirects are recorded.

use std::collections::{HashMap, HashSet};

use ferropress_core::REDIRECT_TYPE;
use ferropress_core::id_fence::{delete_all_retiring_ids, delete_retiring_id};
use ferropress_core::redirects::{Destination, RedirectOrigin, StoredPaths, path_from_decoded};
use ferropress_core::value::{Object, ObjectId, TypeName};

use super::super::tree::{TermRow, archive_path};
use crate::AppState;
use crate::admin::{AdminError, content_ops};

/// Where a term archive answers beneath its path that a redirect row can name exactly:
/// page 1 and both feeds. Its later pages are matched by [`later_page_of`].
const ARCHIVE_URL_SUFFIXES: [&str; 3] = ["", "/feed", "/feed/atom"];

/// What takes the URL, as the manual-redirect 409 names it.
const WHAT: &str = "a category or tag archive";

/// One term's archive path key (`category/fiction`) before and after a write.
pub(super) struct ArchiveMove {
    pub old: String,
    pub new: String,
}

/// The archive moves of `moved` (a term and its descendants) from the tree `before` the write
/// to the tree `after` it, in taxonomy `taxonomy_key`; a term whose path is unchanged is left
/// out.
pub(super) fn archive_moves(
    taxonomy_key: &str,
    before: &HashMap<u64, TermRow>,
    after: &HashMap<u64, TermRow>,
    moved: &[u64],
) -> Vec<ArchiveMove> {
    moved
        .iter()
        .map(|&id| ArchiveMove {
            old: archive_path(taxonomy_key, before, id),
            new: archive_path(taxonomy_key, after, id),
        })
        .filter(|m| m.old != m.new)
        .collect()
}

/// The page number when `path` (a redirect path, escaped form) is a later page of the
/// archive at `base` (escaped, absolute): `{base}/page/{n}` with `n >= 2` written as the
/// public site serves it (`ferropress_serve::strip_page_suffix`: no `page/1`, no `page/02`).
fn later_page_of(path: &str, base: &str) -> Option<usize> {
    let rest = path.strip_prefix(base)?.strip_prefix('/')?;
    match ferropress_serve::strip_page_suffix(rest) {
        Some(("", n)) => Some(n),
        _ => None,
    }
}

/// Every redirect row with its paths. The table is low-volume, and neither a destination
/// nor a page number inside a source can be looked up by index.
async fn redirect_rows(state: &AppState) -> Result<Vec<(Object, StoredPaths)>, AdminError> {
    Ok(state
        .store
        .scan(&TypeName::from(REDIRECT_TYPE))
        .await?
        .into_iter()
        .filter_map(|row| StoredPaths::of_row(&row).map(|paths| (row, paths)))
        .collect())
}

/// Refuse the write (409) if a manual redirect starts at any URL the archives at `keys`
/// (path keys, `category/fiction`) are about to answer at: the archive itself, its feeds or
/// one of its later pages. Called under [`AppState::redirect_lock`], before the write.
pub(in crate::admin) async fn ensure_no_manual_redirects(
    state: &AppState,
    keys: &[&str],
) -> Result<(), AdminError> {
    if keys.is_empty() {
        return Ok(());
    }
    for key in keys {
        for suffix in ARCHIVE_URL_SUFFIXES {
            content_ops::ensure_no_manual_redirect_for(state, &format!("{key}{suffix}"), WHAT)
                .await?;
        }
    }
    let rows = redirect_rows(state).await?;
    for key in keys {
        let base = path_from_decoded(&format!("/{key}"));
        let manual = rows.iter().find(|(row, paths)| {
            RedirectOrigin::of_row(row).is_manual() && later_page_of(&paths.from, &base).is_some()
        });
        if let Some((_, paths)) = manual {
            return Err(content_ops::manual_redirect_conflict(
                &paths.from,
                &paths.to.stored(),
                WHAT,
            ));
        }
    }
    Ok(())
}

/// Retire every automatic redirect from a URL the archive at `key` now answers at: the
/// archive, its feeds and its later pages. A manual one was refused before the write
/// ([`ensure_no_manual_redirects`]). Called under [`AppState::redirect_lock`], after it.
pub(super) async fn retire_auto_redirects(state: &AppState, key: &str) -> Result<(), AdminError> {
    for suffix in ARCHIVE_URL_SUFFIXES {
        content_ops::retire_redirects_at(state, &format!("{key}{suffix}")).await?;
    }
    let base = path_from_decoded(&format!("/{key}"));
    let pages: Vec<ObjectId> = redirect_rows(state)
        .await?
        .iter()
        .filter(|(row, paths)| {
            !RedirectOrigin::of_row(row).is_manual() && later_page_of(&paths.from, &base).is_some()
        })
        .map(|(row, _)| row.id)
        .collect();
    delete_all_retiring_ids(state.store.as_ref(), &TypeName::from(REDIRECT_TYPE), &pages).await?;
    Ok(())
}

/// Record the redirects of `moves`, written already: each old archive URL forwards to the
/// new one, the new one's URLs are no redirect sources, and redirects to an old one follow
/// it. `after` is the taxonomy's whole tree after the write: an old URL an archive answers
/// at again (none can today: two terms of one taxonomy never share a path) gets no
/// redirect. The live taxonomy set can't say that yet; it catches up only when the regen
/// loop sees this write.
///
/// The whole batch (a term and every descendant it carried) reads the Redirect table once,
/// however many terms moved: what `content_ops::move_redirects` does for one URL, done
/// for every URL of the batch around one scan. That gives what moving the URLs one at a
/// time would, because no URL of the batch is both an old and a new one: a move never
/// puts a term under itself, so the new paths share no prefix with the old ones.
pub(super) async fn record(
    state: &AppState,
    taxonomy_key: &str,
    after: &HashMap<u64, TermRow>,
    moves: &[ArchiveMove],
) -> Result<(), AdminError> {
    let live: HashSet<String> = after
        .keys()
        .map(|&id| archive_path(taxonomy_key, after, id))
        .collect();
    let archive_owned = |abs: &str| {
        let key = abs.trim_matches('/');
        let base = key
            .strip_suffix("/feed/atom")
            .or_else(|| key.strip_suffix("/feed"))
            .unwrap_or(key);
        live.contains(base)
    };
    // Every URL the batch moves, `(old, new)`, decoded: each archive and its two feeds.
    let urls: Vec<(String, String)> = moves
        .iter()
        .flat_map(|m| {
            ARCHIVE_URL_SUFFIXES
                .iter()
                .map(|suffix| (format!("/{}{suffix}", m.old), format!("/{}{suffix}", m.new)))
        })
        .filter(|(old, new)| old != new)
        .collect();
    debug_assert!(
        urls.iter()
            .all(|(old, _)| urls.iter().all(|(_, new)| new != old)),
        "a batch of archive moves never takes a URL it moves away from"
    );

    // 1. The new URLs are live now: no automatic redirect may start at one (a manual one
    //    refused the write). Looked up by source, which is indexed.
    for (_, new) in &urls {
        content_ops::retire_auto_redirects_from(state, new).await?;
    }
    // 2. The one scan: each redirect settled against the whole batch.
    settle_redirects(state, moves, &urls).await?;
    // 3. Each old URL forwards to its new one.
    for (old, new) in &urls {
        content_ops::upsert_redirect(state, old, new, &archive_owned).await?;
    }
    Ok(())
}

/// The part of [`record`] that reads the whole Redirect table, once for the batch. Each
/// redirect, in this order of precedence:
///
/// * an automatic one from a later page of a new archive (`{new}/page/{n}`) is retired:
///   the archive answers there now (a manual one refused the write);
/// * one to an old archive URL (whatever `?query`/`#fragment` follows) is repointed to the
///   new one, as a post or page move repoints;
/// * one to a later page of an old archive is repointed to the same page of the new one,
///   so it arrives in one hop rather than through the public site's page carry.
///
/// A repointed redirect that would point at its own source is retired instead (it is
/// automatic: a manual one from a URL of the new archive was refused before the write).
async fn settle_redirects(
    state: &AppState,
    moves: &[ArchiveMove],
    urls: &[(String, String)],
) -> Result<(), AdminError> {
    let bases: Vec<(String, String)> = moves
        .iter()
        .map(|m| {
            (
                path_from_decoded(&format!("/{}", m.old)),
                path_from_decoded(&format!("/{}", m.new)),
            )
        })
        .collect();
    let escaped: Vec<(String, String)> = urls
        .iter()
        .map(|(old, new)| (path_from_decoded(old), path_from_decoded(new)))
        .collect();
    let redirect = TypeName::from(REDIRECT_TYPE);
    for (row, paths) in redirect_rows(state).await? {
        let takes_new_page = bases
            .iter()
            .any(|(_, new)| later_page_of(&paths.from, new).is_some());
        if takes_new_page && !RedirectOrigin::of_row(&row).is_manual() {
            delete_retiring_id(state.store.as_ref(), &redirect, row.id).await?;
            continue;
        }
        let Some(to) = repointed_destination(&paths.to, &escaped, &bases) else {
            continue;
        };
        if to.local_path() == Some(paths.from.as_str()) {
            delete_retiring_id(state.store.as_ref(), &redirect, row.id).await?;
            continue;
        }
        let repointed = StoredPaths {
            from: paths.from.clone(),
            to,
        };
        state
            .store
            .update(&redirect, row.id, repointed.fields())
            .await?;
    }
    Ok(())
}

/// Where a redirect to `to` points once the batch has moved: an old archive URL (`urls`,
/// escaped) becomes its new one, a later page of an old archive (`bases`, escaped) the same
/// page of the new one, each keeping its `?query`/`#fragment`. `None` when `to` is neither.
fn repointed_destination(
    to: &Destination,
    urls: &[(String, String)],
    bases: &[(String, String)],
) -> Option<Destination> {
    if let Some(moved) = urls.iter().find_map(|(old, new)| to.repointed(old, new)) {
        return Some(moved);
    }
    let Destination::Local { path, suffix } = to else {
        return None;
    };
    bases.iter().find_map(|(old, new)| {
        later_page_of(path, old).map(|n| Destination::Local {
            path: format!("{new}/page/{n}"),
            suffix: suffix.clone(),
        })
    })
}
