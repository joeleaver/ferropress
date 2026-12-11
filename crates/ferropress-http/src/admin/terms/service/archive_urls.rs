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
//! A move also records, through the bookkeeping a post or page move uses
//! ([`content_ops::move_redirects`]), an automatic 301 from the old archive path and from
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
    for m in moves {
        for suffix in ARCHIVE_URL_SUFFIXES {
            content_ops::move_redirects(
                state,
                &format!("/{}{suffix}", m.old),
                &format!("/{}{suffix}", m.new),
                &archive_owned,
            )
            .await?;
        }
        retire_auto_redirects(state, &m.new).await?;
        repoint_later_pages(state, m).await?;
    }
    Ok(())
}

/// Repoint every redirect to a later page of the old archive (`{old}/page/{n}`, keeping any
/// `?query`/`#fragment`) to the same page of the new one, so it arrives in one hop rather
/// than through the public site's page carry. One that would now point at its own source is
/// retired instead: it is automatic, since a manual redirect from a URL of the new archive
/// was refused before the write.
async fn repoint_later_pages(state: &AppState, m: &ArchiveMove) -> Result<(), AdminError> {
    let old_base = path_from_decoded(&format!("/{}", m.old));
    let new_base = path_from_decoded(&format!("/{}", m.new));
    for (row, paths) in redirect_rows(state).await? {
        let Destination::Local { path, suffix } = &paths.to else {
            continue;
        };
        let Some(n) = later_page_of(path, &old_base) else {
            continue;
        };
        let to_path = format!("{new_base}/page/{n}");
        // A row from the new page itself would become a self-loop. None is left by now (a
        // manual one refused the move, an automatic one was just retired), but a loop is
        // never written: it is dropped, as `move_redirects` drops its own.
        if paths.from == to_path {
            delete_retiring_id(state.store.as_ref(), &TypeName::from(REDIRECT_TYPE), row.id)
                .await?;
            continue;
        }
        let repointed = StoredPaths {
            from: paths.from.clone(),
            to: Destination::Local {
                path: to_path,
                suffix: suffix.clone(),
            },
        };
        state
            .store
            .update(&TypeName::from(REDIRECT_TYPE), row.id, repointed.fields())
            .await?;
    }
    Ok(())
}
