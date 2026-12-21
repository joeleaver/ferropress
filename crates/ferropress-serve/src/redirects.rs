//! Live redirect table for the public read path — WP-style 301 on a moved URL.
//!
//! When a `Page` (or `Post`) is renamed or re-parented its public URL moves. Rather than
//! 404 the old URL (correct, but link-losing) the admin handler records a
//! [`Redirect`](ferropress_core::REDIRECT_TYPE)`{from_path, to_path, status_code}` so the old
//! URL **301s** to the new one — SEO-preserving, WP parity. Site owners also manage rows by
//! hand (the admin Redirects screen, WordPress's Redirection plugin), including redirects to
//! another site and 302/307/308 statuses.
//!
//! Every rule about a row — its canonical paths, a local or off-site destination, the allowed
//! statuses — lives in [`ferropress_core::redirects`], which this table, the admin API and the
//! admin SPA share: a stored row's paths are read with [`StoredPaths::of_row`] (in the escaped
//! form, whichever form the row was written in), a request path is keyed with [`lookup_key`]
//! (percent-decoded once, then written in that same form), and a hit's `Location` is
//! [`Destination::location`].
//!
//! The table is resolved **live**, exactly like [`SiteSettings`](crate::settings) and the
//! [`AuthorDirectory`](crate::authors): an in-memory [`RedirectMap`] refreshed off the change
//! feed, on a `Redirect`-only subscription followed beside the regen loop
//! ([`ServeEngine::run_regen`](crate::ServeEngine::run_regen)), so a redirect never waits for the loop's queued
//! cache work. A `Redirect` create/update/delete rides the feed to EVERY instance, so
//! the HTTP read path answers it on every node with no page regeneration — the
//! multi-instance-correct property the per-instance alternatives (an in-memory old-path map,
//! or an admin-only local eviction) could not offer.
//! [`ServeEngine::start_regen`](crate::ServeEngine::start_regen) seeds it with
//! [`load_redirects`] (after subscribing, before the server answers a request), and the
//! follower fully reloads it on each `Redirect` change, folding every change already queued
//! into one reload (a full rescan sidesteps any incremental-staleness worry — the same
//! discipline the settings snapshot uses — and a burst of writes costs one rescan, not one
//! each).

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use ferropress_core::REDIRECT_TYPE;
use ferropress_core::error::Result;
use ferropress_core::redirects::{
    DEFAULT_REDIRECT_STATUS, Destination, REDIRECT_STATUSES, StoredPaths, lookup_key,
};
use ferropress_core::store::RhypeStore;
use ferropress_core::value::{TypeName, Value};
use parking_lot::RwLock;

/// Normalize a site path for redirect keying — re-exported from
/// [`ferropress_core::redirects`], the one copy every caller shares.
pub use ferropress_core::redirects::normalize_path;

/// A hard cap on how many redirect hops [`RedirectMap::lookup`] will follow. A moved page's
/// chain is collapsed at write time and the admin API refuses a hand-made loop, so this is a
/// defensive bound: a long hand-made chain, or a cycle written around the API, can never loop
/// or make a request walk the table unboundedly.
const MAX_REDIRECT_HOPS: usize = 8;

/// A redirect target: where to send the browser + the HTTP status to use.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RedirectTarget {
    /// The `Location` header value: a percent-encoded local path (`"/company/team"`), or an
    /// absolute `http(s)` URL on another site.
    pub to: String,
    /// The HTTP redirect status: 301, 302, 307 or 308.
    pub status: u16,
}

/// One row of the table: where it points, and with which status.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Entry {
    to: Destination,
    status: u16,
}

/// In-memory map from a source path (escaped form, absolute, no trailing slash) to its
/// redirect. Cheap to clone (reloaded wholesale on a `Redirect` change) and read (a
/// `HashMap` lookup, no store round-trip).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RedirectMap {
    by_from: HashMap<String, Entry>,
}

impl RedirectMap {
    /// Build a map from `(from_path, to_path, status)` triples written in the escaped form (as
    /// a row stores them now) — for tests. See [`insert`](Self::insert) for how each is read.
    pub fn from_triples(triples: impl IntoIterator<Item = (String, String, u32)>) -> Self {
        let mut map = RedirectMap::default();
        for (from, to, status) in triples {
            map.insert(
                StoredPaths {
                    from: normalize_path(&from),
                    to: Destination::from_stored(&to),
                },
                status,
            );
        }
        map
    }

    /// Insert one row's paths (escaped form, as [`StoredPaths::of_row`] reads them). A status
    /// outside 301/302/307/308 serves as the default 301. A self-redirect or a from-root entry
    /// is dropped so the table can never redirect the front page or loop on itself.
    fn insert(&mut self, paths: StoredPaths, status: u32) {
        let StoredPaths { from, to } = paths;
        if to.local_path() == Some(from.as_str()) || from == "/" {
            return;
        }
        let status = if REDIRECT_STATUSES.contains(&status) {
            status
        } else {
            DEFAULT_REDIRECT_STATUS
        };
        let status = u16::try_from(status).expect("every redirect status fits a u16");
        self.by_from.insert(from, Entry { to, status });
    }

    /// Resolve a request path to its FINAL redirect target, following a chain to its
    /// terminus — bounded by [`MAX_REDIRECT_HOPS`] with a visited-set, so a stray chain or
    /// cycle can never loop. `None` when the path is not a redirect source.
    ///
    /// `path` is the request path as the browser sent it (percent-encoded); one whose escapes
    /// aren't UTF-8 is no redirect source ([`lookup_key`]). A chain is only
    /// followed through LOCAL destinations — an off-site one ends it. A collapsed chain's
    /// status is what the hops promise together ([`combine_status`]): permanent only if every
    /// hop is, method-preserving only if every hop is.
    pub fn lookup(&self, path: &str) -> Option<RedirectTarget> {
        let (to, status) = self.follow(&lookup_key(path)?)?;
        Some(RedirectTarget {
            to: to.location(),
            status,
        })
    }

    /// A page past the first of an archive that moved: `{base}/page/{n}` (`n >= 2`), when the
    /// table redirects `{base}` (a chain followed as in [`lookup`](Self::lookup)) to a local
    /// path with no `?query`/`#fragment` that `archive_owns` says is a live term archive,
    /// answers `{that archive}/page/{n}` with the chain's status. A renamed category records
    /// one redirect from its old path rather than one per page, since its page count changes
    /// as posts come and go; this sends every old page to the same page of the archive.
    ///
    /// `archive_owns` is asked with the destination's path DECODED, as the live taxonomy set
    /// stores slugs. A destination that is no live archive (a moved post or page, an off-site
    /// URL) carries nothing: only an archive has pages. The read path asks this only once the
    /// request has found nothing else (no route, archive, redirect or content), so it never
    /// hides a real page whose own path ends in `page/{n}`.
    pub fn lookup_archive_page(
        &self,
        path: &str,
        archive_owns: impl Fn(&str) -> bool,
    ) -> Option<RedirectTarget> {
        let key = lookup_key(path)?;
        let (base, n) = crate::strip_page_suffix(key.trim_start_matches('/'))?;
        if base.is_empty() {
            return None;
        }
        let (to, status) = self.follow(&format!("/{base}"))?;
        let Destination::Local {
            path: archive,
            suffix,
        } = to
        else {
            return None;
        };
        if !suffix.is_empty() || !archive_owns(&ferropress_core::decode_request_path(archive)?) {
            return None;
        }
        Some(RedirectTarget {
            to: format!("{}/page/{n}", to.location().trim_end_matches('/')),
            status,
        })
    }

    /// The comments feed of a post or page that moved: `{base}/feed` or `{base}/feed/atom`,
    /// when the table redirects `{base}` (a chain followed as in [`lookup`](Self::lookup)) to
    /// a local path with no `?query`/`#fragment`. Answers that destination DECODED (as posts
    /// and pages store their paths), for the caller to check it is a live post or page, and
    /// `{that path}/feed` (or `…/feed/atom`) with the chain's status. An imported post's old
    /// permalink (`/2023/11/06/hello-world`) records one redirect, not one per feed, as
    /// WordPress's old-slug redirect also carries the feed along. The read path asks this only
    /// once the request has found nothing else, so it never hides anything at the path itself.
    pub fn lookup_moved_feed(&self, path: &str) -> Option<(String, RedirectTarget)> {
        let key = lookup_key(path)?;
        let (base, feed) = match key.strip_suffix("/feed/atom") {
            Some(base) => (base, "/feed/atom"),
            None => (key.strip_suffix("/feed")?, "/feed"),
        };
        if base.is_empty() {
            return None;
        }
        let (to, status) = self.follow(base)?;
        let Destination::Local {
            path: entry,
            suffix,
        } = to
        else {
            return None;
        };
        if !suffix.is_empty() {
            return None;
        }
        let decoded = ferropress_core::decode_request_path(entry)?;
        Some((
            decoded,
            RedirectTarget {
                to: format!("{}{feed}", to.location().trim_end_matches('/')),
                status,
            },
        ))
    }

    /// Follow the redirect at `start` (a key in the escaped form) to its FINAL destination —
    /// bounded by [`MAX_REDIRECT_HOPS`] with a visited-set, so a stray chain or cycle can never
    /// loop — with the status the hops promise together. `None` when `start` is no source.
    fn follow(&self, start: &str) -> Option<(&Destination, u16)> {
        let first = self.by_from.get(start)?;
        let mut to = &first.to;
        let mut status = first.status;
        let mut seen: HashSet<&str> = HashSet::from([start]);
        for _ in 0..MAX_REDIRECT_HOPS {
            // Stop at an off-site destination, at one we've already visited (a cycle), or at
            // one that is no redirect source; else collapse through it.
            let Some(next_key) = to.local_path() else {
                break;
            };
            if !seen.insert(next_key) {
                break;
            }
            match self.by_from.get(next_key) {
                Some(next) => {
                    to = &next.to;
                    status = combine_status(status, next.status);
                }
                None => break,
            }
        }
        Some((to, status))
    }

    /// Number of redirects in the table (tests + tracing).
    pub fn len(&self) -> usize {
        self.by_from.len()
    }

    /// Whether the table is empty.
    pub fn is_empty(&self) -> bool {
        self.by_from.is_empty()
    }
}

/// The status of two redirect hops collapsed into one. It is permanent (301/308) only when
/// both are — else a browser would cache, forever, a hop the owner marked temporary — and
/// method-preserving (307/308) only when both are.
fn combine_status(a: u16, b: u16) -> u16 {
    let permanent = matches!(a, 301 | 308) && matches!(b, 301 | 308);
    let keeps_method = matches!(a, 307 | 308) && matches!(b, 307 | 308);
    match (permanent, keeps_method) {
        (true, true) => 308,
        (true, false) => 301,
        (false, true) => 307,
        (false, false) => 302,
    }
}

/// Read the whole redirect table from the store (one `Redirect` scan). Used for the boot seed
/// AND the per-change reload — redirects are low-volume, so a full reload on each change is
/// cheap and robust (no from-path-edit staleness). Rows with a missing `from_path`/`to_path`,
/// a self-redirect, or a from-root are skipped (never serve a loop or shadow the front page).
pub async fn load_redirects(store: &Arc<dyn RhypeStore>) -> Result<RedirectMap> {
    let mut map = RedirectMap::default();
    for r in store.scan(&TypeName::from(REDIRECT_TYPE)).await? {
        let Some(paths) = StoredPaths::of_row(&r) else {
            continue;
        };
        let status = match r.get("status_code") {
            Some(Value::U32(c)) => *c,
            _ => DEFAULT_REDIRECT_STATUS,
        };
        map.insert(paths, status);
    }
    Ok(map)
}

/// A cheaply-cloneable handle to the current live [`RedirectMap`], shared between the HTTP
/// read path (which 301s a moved URL) and the engine's redirect feed follower (which reloads it
/// off the feed, see [`ServeEngine::run_regen`](crate::ServeEngine::run_regen)). Same
/// read/write discipline as [`AuthorsHandle`](crate::authors::AuthorsHandle) /
/// [`SettingsHandle`](crate::settings::SettingsHandle): reads clone the inner `Arc` under a
/// short read lock; a reload swaps the `Arc` under a short write lock.
#[derive(Clone)]
pub struct RedirectHandle(Arc<RwLock<Arc<RedirectMap>>>);

impl RedirectHandle {
    /// Seed the handle with an initial table (built at startup from the store).
    pub fn new(initial: RedirectMap) -> Self {
        Self(Arc::new(RwLock::new(Arc::new(initial))))
    }

    /// The current table snapshot (cheap `Arc` clone).
    pub fn current(&self) -> Arc<RedirectMap> {
        Arc::clone(&self.0.read())
    }

    /// Replace the current table (a full reload).
    pub fn set(&self, next: RedirectMap) {
        *self.0.write() = Arc::new(next);
    }

    /// Resolve a request path to its redirect target, if any (the HTTP read path's entry point).
    pub fn lookup(&self, path: &str) -> Option<RedirectTarget> {
        self.current().lookup(path)
    }

    /// [`RedirectMap::lookup_archive_page`] on the current table.
    pub fn lookup_archive_page(
        &self,
        path: &str,
        archive_owns: impl Fn(&str) -> bool,
    ) -> Option<RedirectTarget> {
        self.current().lookup_archive_page(path, archive_owns)
    }

    /// [`RedirectMap::lookup_moved_feed`] on the current table.
    pub fn lookup_moved_feed(&self, path: &str) -> Option<(String, RedirectTarget)> {
        self.current().lookup_moved_feed(path)
    }
}

impl Default for RedirectHandle {
    /// An empty table — the state before the store is read (and what tests get without wiring
    /// redirects; every path resolves normally, none 301s).
    fn default() -> Self {
        Self::new(RedirectMap::default())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn triple(from: &str, to: &str, status: u32) -> (String, String, u32) {
        (from.to_owned(), to.to_owned(), status)
    }

    #[test]
    fn lookup_matches_regardless_of_trailing_slash() {
        let map = RedirectMap::from_triples([triple("about", "/company", 301)]);
        let hit = map.lookup("/about/").expect("trailing slash still matches");
        assert_eq!(hit.to, "/company");
        assert_eq!(hit.status, 301);
        assert!(map.lookup("/elsewhere").is_none());
    }

    #[test]
    fn self_and_root_redirects_are_dropped() {
        let map = RedirectMap::from_triples([
            triple("about", "/about", 301), // self → dropped
            triple("/", "/home", 301),      // from root → dropped
            triple("old", "/new", 301),
        ]);
        assert_eq!(map.len(), 1);
        assert!(map.lookup("/about").is_none());
        assert!(map.lookup("/").is_none());
        assert_eq!(map.lookup("/old").unwrap().to, "/new");
    }

    #[test]
    fn lookup_follows_a_chain_to_its_terminus() {
        // a → b → c should resolve /a straight to /c (defensive collapse at read time).
        let map = RedirectMap::from_triples([triple("a", "/b", 301), triple("b", "/c", 301)]);
        assert_eq!(map.lookup("/a").unwrap().to, "/c");
        assert_eq!(map.lookup("/b").unwrap().to, "/c");
    }

    /// Issue #97: a renamed archive records one redirect, from its path; its later pages
    /// follow it to the same page of the live archive it now points at.
    #[test]
    fn a_later_page_follows_its_archives_redirect_to_a_live_archive() {
        let map = RedirectMap::from_triples([
            triple("/category/old", "/category/mid", 301),
            triple("/category/mid", "/category/caf%C3%A9", 301),
            triple("/category/temp", "/category/new", 302),
            triple("/category/query", "/category/new?x=1", 301),
            triple("/category/offsite", "https://example.com/c", 301),
            triple("/moved-page", "/new-page", 301),
        ]);
        let live = |path: &str| ["/category/café", "/category/new"].contains(&path);

        // A chain is followed, the archive asked about decoded, the Location encoded.
        let hit = map
            .lookup_archive_page("/category/old/page/3", live)
            .unwrap();
        assert_eq!(hit.to, "/category/caf%C3%A9/page/3");
        assert_eq!(hit.status, 301);
        // The chain's status carries over.
        let hit = map
            .lookup_archive_page("/category/temp/page/2", live)
            .unwrap();
        assert_eq!((hit.to.as_str(), hit.status), ("/category/new/page/2", 302));

        // Only a canonical later page: not page 1, not `02`, not the front page's pages.
        assert!(
            map.lookup_archive_page("/category/temp/page/1", live)
                .is_none()
        );
        assert!(
            map.lookup_archive_page("/category/temp/page/02", live)
                .is_none()
        );
        assert!(map.lookup_archive_page("/page/2", live).is_none());
        // Only to a live archive, with no query or fragment of its own.
        assert!(
            map.lookup_archive_page("/moved-page/page/2", live)
                .is_none()
        );
        assert!(
            map.lookup_archive_page("/category/offsite/page/2", live)
                .is_none()
        );
        assert!(
            map.lookup_archive_page("/category/query/page/2", live)
                .is_none()
        );
        assert!(
            map.lookup_archive_page("/category/temp/page/2", |_| false)
                .is_none()
        );
        // A base with no redirect carries nothing.
        assert!(
            map.lookup_archive_page("/category/none/page/2", live)
                .is_none()
        );
    }

    #[test]
    fn lookup_terminates_on_a_cycle() {
        // a → b → a: the bounded, visited-guarded follow must not loop.
        let map = RedirectMap::from_triples([triple("a", "/b", 301), triple("b", "/a", 301)]);
        // Whichever terminus it settles on, it must return (not hang) and be one of the two.
        let hit = map.lookup("/a").expect("still resolves");
        assert!(hit.to == "/a" || hit.to == "/b");
    }

    #[test]
    fn an_encoded_request_path_matches_its_decoded_row_and_location_is_encoded() {
        let map = RedirectMap::from_triples([triple("/café", "/thé?x=é", 301)]);
        let hit = map.lookup("/caf%C3%A9/").expect("the encoded path matches");
        assert_eq!(hit.to, "/th%C3%A9?x=%C3%A9");
    }

    #[test]
    fn a_stored_source_is_never_decoded_a_second_time() {
        // An owner who typed `/a%2541` (the literal path `/a%41`) stored `/a%2541`; a browser
        // asks for that path as `/a%2541`. Decoding the stored source would key it as `/aA`.
        let map = RedirectMap::from_triples([triple("/a%2541", "/x", 301)]);
        assert_eq!(map.lookup("/a%2541").expect("its own request").to, "/x");
        assert!(map.lookup("/aA").is_none(), "not the twice-decoded path");
        // And `/aA` is a different source that can sit beside it.
        let map =
            RedirectMap::from_triples([triple("/a%2541", "/x", 301), triple("/aA", "/y", 301)]);
        assert_eq!(map.len(), 2);
        assert_eq!(map.lookup("/a%2541").unwrap().to, "/x");
        assert_eq!(map.lookup("/aA").unwrap().to, "/y");
        assert_eq!(map.lookup("/a%41").unwrap().to, "/y");
    }

    #[test]
    fn a_source_with_spaces_matches_its_encoded_request() {
        let map = RedirectMap::from_triples([triple("/my%20old%20page", "/new", 301)]);
        assert_eq!(map.lookup("/my%20old%20page").expect("matches").to, "/new");
        assert_eq!(map.lookup("/my%20old%20page/").expect("matches").to, "/new");
        // Bytes that aren't UTF-8 match nothing, not the literal text `%FF`.
        let map = RedirectMap::from_triples([triple("/a%25FF", "/new", 301)]);
        assert!(map.lookup("/a%FF").is_none());
        assert!(map.lookup("/a%25FF").is_some());
    }

    #[test]
    fn a_redirect_to_an_escaped_question_mark_does_not_loop() {
        // Issue #83: `/x` → the path `/x?y` sends `Location: /x%3Fy`, which `/x` doesn't
        // match, so the browser lands on `/x%3Fy` rather than coming back to `/x`.
        let map = RedirectMap::from_triples([triple("/x", "/x%3Fy", 301)]);
        assert_eq!(map.lookup("/x").expect("redirects").to, "/x%3Fy");
        assert!(map.lookup("/x%3Fy").is_none());
        let map = RedirectMap::from_triples([triple("/x", "/x%23y?q=1", 302)]);
        assert_eq!(map.lookup("/x").unwrap().to, "/x%23y?q=1");
    }

    #[test]
    fn an_off_site_destination_is_served_verbatim_and_ends_a_chain() {
        let map = RedirectMap::from_triples([
            triple("/a", "/b", 308),
            triple("/b", "https://example.com/x?y=1", 302),
        ]);
        let hit = map.lookup("/a").expect("resolves");
        assert_eq!(hit.to, "https://example.com/x?y=1");
        // A temporary hop makes the collapsed redirect temporary.
        assert_eq!(hit.status, 302);
        assert_eq!(map.lookup("/b").unwrap().status, 302);
    }

    #[test]
    fn a_collapsed_chain_is_permanent_or_method_preserving_only_if_every_hop_is() {
        for (a, b, want) in [
            (301, 301, 301),
            (308, 308, 308),
            (301, 308, 301),
            (308, 307, 307),
            (307, 307, 307),
            (301, 302, 302),
            (302, 308, 302),
            (301, 307, 302),
        ] {
            let map = RedirectMap::from_triples([triple("/a", "/b", a), triple("/b", "/c", b)]);
            let hit = map.lookup("/a").unwrap();
            assert_eq!((hit.to.as_str(), hit.status), ("/c", want), "{a} then {b}");
        }
    }

    #[test]
    fn each_allowed_status_is_served_and_any_other_is_a_301() {
        for code in [301, 302, 307, 308] {
            let map = RedirectMap::from_triples([triple("/a", "/b", code)]);
            assert_eq!(u32::from(map.lookup("/a").unwrap().status), code);
        }
        for code in [200, 303, 404, 0] {
            let map = RedirectMap::from_triples([triple("/a", "/b", code)]);
            assert_eq!(map.lookup("/a").unwrap().status, 301, "{code}");
        }
    }
}
