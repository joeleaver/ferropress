//! A term's public URLs when its slug or parent changes: the redirects from where its
//! archive was to where it is now, for the term and every descendant whose path holds it.
//!
//! A term archive answers at its path (`/category/fiction`), at `/page/{n}` beneath it, and
//! at its two feeds (`…/feed`, `…/feed/atom`). A move records, through the same bookkeeping
//! a post or page move uses ([`content_ops::move_redirects`]), an automatic 301 from the
//! archive path and from each feed path to the new one, and repoints every redirect that
//! pointed at an old one. The paginated pages need no row each: the public site sends
//! `{old}/page/{n}` to the same page of the archive `{old}` redirects to
//! (`ferropress_serve::RedirectMap::lookup_archive_page`), whatever the page count is then.
//!
//! As for content, a move onto a URL an administrator's (manual) redirect starts from is
//! refused, so a redirect and a live archive never share a path; the caller holds
//! [`AppState::redirect_lock`] from that check until the redirects are recorded.

use std::collections::{HashMap, HashSet};

use super::super::tree::{TermRow, archive_path};
use crate::AppState;
use crate::admin::{AdminError, content_ops};

/// Where a term archive answers beneath its path, page 1 and both feeds; `/page/{n}` is
/// carried by the public site's redirect lookup instead (see the module docs).
const ARCHIVE_URL_SUFFIXES: [&str; 3] = ["", "/feed", "/feed/atom"];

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

/// Refuse the write (409) if a manual redirect starts at any URL the moved archives are about
/// to answer at: the archive would hide it, and content never deletes an administrator's
/// redirect. Called under [`AppState::redirect_lock`], before the write.
pub(super) async fn ensure_no_manual_redirects(
    state: &AppState,
    moves: &[ArchiveMove],
) -> Result<(), AdminError> {
    for m in moves {
        for suffix in ARCHIVE_URL_SUFFIXES {
            content_ops::ensure_no_manual_redirect_for(
                state,
                &format!("{}{suffix}", m.new),
                "a category or tag archive",
            )
            .await?;
        }
    }
    Ok(())
}

/// Record the redirects of `moves`, written already: each old archive URL forwards to the
/// new one and redirects to an old one follow it. `after` is the taxonomy's whole tree after
/// the write: an old URL an archive answers at again (none can today: two terms of one
/// taxonomy never share a path) gets no redirect. The live taxonomy set can't say that yet;
/// it catches up only when the regen loop sees this write.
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
    }
    Ok(())
}
