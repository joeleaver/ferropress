//! The prerender cache: versioned writes that can never replace a newer render.
//!
//! Two kinds of writer fill the cache. The regen loop writes or evicts an entry for each
//! committed change; a request that misses builds the entry from the store and writes it
//! through. Both may run at once, on one server or on several sharing one blob store, and a
//! request's build can be overtaken by a change between the build and the write. So every
//! write goes through [`BlobStore::put_versioned`] with the version of the data it was built
//! from, and every eviction leaves a versioned tombstone (or a prefix floor) rather than a
//! hole a slower writer could refill with older bytes.
//!
//! # Versions
//!
//! A cell version is `(commit << 64) | epoch`:
//!
//!   * The regen loop writes and evicts for change `c` at `(c, 0)`
//!     ([`commit_version`]).
//!   * A request render is written at its [`RenderTicket`]'s tag: this instance's cache
//!     clock, read before the render reads anything. The clock rises to `(c, 0)` only once
//!     change `c` is fully applied (its effects on the live handles included, which renders
//!     bake: the taxonomy forest, `posts_per_page`, the front page). So a tag is a truthful
//!     lower bound: a render tagged below `(m, 0)` may predate commit `m`; one tagged at or
//!     above it does not.
//!   * A full rebuild (startup, a feed gap, a change that could not be fully applied)
//!     reads the store's head commit `h` after subscribing to the feed, floors the whole
//!     cache at `(h, 0)` ([`supersede_to_head`](PrerenderCache::supersede_to_head)),
//!     reloads the live state, and moves the clock to the floor. The reloaded state
//!     reflects every commit `<= h`, so the clock is truthful, and every commit above `h`
//!     arrives on the feed. The floor hides every entry that could predate a commit
//!     `<= h`, the ones this instance missed or failed to evict among them, and refuses
//!     every render (this instance's in flight, or a lagging peer's) tagged below it. An
//!     entry at or above `(h, 0)` already reflects every commit `<= h` and stays.
//!
//! Every commit is either applied by a regen loop at `(c, 0)`, which supersedes each render
//! that could predate it, or covered by a rebuild's floor. So no write can put back bytes
//! older than a change that already reached the cache.
//!
//! # A dead regen loop stops the fills and the reads
//!
//! The argument above needs this instance's regen loop to keep applying changes: a render
//! tagged `(c, 0)` is safe only because every later commit will be applied, superseding it.
//! Once the loop ends (the feed closed, the task returned, failed or panicked), nothing
//! here will apply the next commit, and a render tagged at the last one applied could be
//! cached stale with no eviction to follow; a restarted peer's floor covers only the
//! versions it can see, and a commit that wrote no cell leaves none. So the loop holds a
//! [`RegenRunning`] guard, and when it drops the clock is *poisoned*: from then on
//! [`begin_render`](PrerenderCache::begin_render) hands out tickets with no tag, whose
//! fills write nothing.
//!
//! The entries already cached go stale the same way: the next change that should evict
//! one will not be applied. So a poisoned cache is not read either: every request renders
//! from the store, which is slower but current, and [`health`](PrerenderCache::health)
//! reports the loop [`Ended`](RegenHealth::Ended) so both health probes fail and the
//! instance is restarted (see [`crate::health`]).
//!
//! The same holds, for a while, during a rebuild (startup, a feed gap, a change that
//! could not be fully applied): until the rebuild has invalidated the cache, an entry it
//! is about to drop may already be stale (the eviction that failed, the change the gap
//! hid). So reads are suspended from the start of a rebuild until its invalidation lands
//! ([`suspend_reads`](PrerenderCache::suspend_reads)), however long that takes to retry.
//!
//! # Restart cost
//!
//! A rebuild's floor is the store's head commit, so it refuses exactly the renders that
//! could be stale: a peer that has applied the head keeps filling the cache, and the
//! entries it already cached stay, across a rolling restart too.
//!
//! # Restoring the store
//!
//! Cell versions are the store's commit numbers, so they only order writes within one
//! history. A store restored from an older backup goes back to an older head and then
//! reuses the commit numbers above it. A rebuild that finds a version above the head's
//! epochs (in the cache, or on this instance's clock) knows the store went back: it
//! invalidates the whole cache above that version instead, so no entry from the gone
//! history is served, and logs an error. That is not enough to keep the cache working,
//! since every regen write stays below the floor until the store's commits pass it, and
//! once they do a cell from the gone history can share a version with a current one. So
//! restoring the store needs the cache cleared too, with every instance stopped (see
//! `docs/releases.md`).
//!
//! # Tombstone growth
//!
//! Evicting a key leaves a tombstone, and a deleted page's tombstone would otherwise stay
//! forever. The regen loop compacts them every [`COMPACT_EVERY`] applied changes:
//! [`BlobStore::compact_tombstones`] swaps them for one floor over the whole cache at the
//! highest version removed, which refuses everything they refused. Floors themselves are
//! bounded by the handful of prefixes the cache invalidates.
//!
//! That floor covers every key, not just the evicted ones, so it also refuses a correct
//! fill from an instance whose clock is below it, a peer that lags this one. Such a fill
//! is only skipped, never a stale page, but a compaction floor at this instance's own
//! clock would refuse every lagging peer's fills until it caught up. So compaction only
//! removes tombstones below the clock this instance had at the previous compaction, one
//! [`COMPACT_EVERY`] round ago ([`CompactionBound`]): a peer is refused by the floor only
//! once it lags a whole round behind. Removing the refusal entirely is not possible: a
//! floor that refused only the evicted keys would have to name each of them, which is
//! what the tombstones it replaces already do.

use std::borrow::Cow;
use std::sync::{Arc, Mutex, MutexGuard};

use ferropress_core::error::Result as CoreResult;
use ferropress_core::ports::{BlobKey, BlobStore, CellVersion, CellWrite, PrefixInvalidation};

use crate::health::{RegenHealth, Stalls};
use crate::{CACHE_PREFIX, FORMS_CLOSED_CACHE_PREFIX};

/// How many applied changes the regen loop lets pass between tombstone compactions.
pub(crate) const COMPACT_EVERY: u64 = 1024;

/// The highest version that names commit `head`: its last epoch.
pub(crate) fn head_ceiling(head: u64) -> CellVersion {
    CellVersion(commit_version(head).0 | u128::from(u64::MAX))
}

/// Whether `floor`, returned by [`PrerenderCache::supersede_to_head`], was raised above a
/// version naming a commit past `head`.
pub(crate) fn passes_head(floor: CellVersion, head: u64) -> bool {
    // The floor is one above the highest version it covers.
    floor.0.saturating_sub(1) > head_ceiling(head).0
}

/// The cell version the regen loop writes and evicts at for commit `commit`.
pub(crate) fn commit_version(commit: u64) -> CellVersion {
    CellVersion(u128::from(commit) << 64)
}

/// The prerender cache: the blob store it lives in plus this instance's cache clock.
///
/// Cheap to clone; clones share the clock. Give the SAME value to the
/// [`ServeEngine`](crate::ServeEngine) and to every read path that serves from it (the
/// composition root takes it from [`ServeEngine::prerender_cache`](crate::ServeEngine::prerender_cache)),
/// so request renders are tagged by the regen loop that keeps the cache current.
///
/// A read path holding a value of its own (from [`new`](Self::new), not the engine's)
/// never caches once a regen loop has started over the same blob store: its clock stays
/// at [`CellVersion::ZERO`], and the startup floor every regen loop raises is above zero,
/// so each of its fills is refused. It still serves what the regen-wired paths cached and
/// renders every miss itself, so it is never wrong, only uncached.
#[derive(Clone)]
pub struct PrerenderCache {
    blobs: Arc<dyn BlobStore>,
    clock: Arc<Mutex<Clock>>,
    /// The clock's version, published for [`applied`](Self::applied) waiters. Written only
    /// while the clock's lock is held, so it never runs ahead of or behind the clock.
    published: Arc<tokio::sync::watch::Sender<CellVersion>>,
    /// The retried steps of the regen loop and its followers that are stalled
    /// ([`crate::health`]).
    stalls: Stalls,
    /// This is the cache of a server that shows every form closed
    /// ([`for_forms_closed`](Self::for_forms_closed)).
    forms_closed: bool,
}

/// The cache clock behind a [`PrerenderCache`] and all its clones.
struct Clock {
    /// The highest version this instance's renders may claim (module docs, "Versions").
    version: CellVersion,
    /// The regen loop that kept the clock truthful has ended (module docs, "A dead regen
    /// loop stops the fills and the reads"). Never cleared.
    poisoned: bool,
    /// A rebuild has not yet invalidated the cache: its entries may be stale (module docs).
    /// How many [`ReadsSuspended`] guards are held.
    reads_suspended: usize,
}

impl PrerenderCache {
    /// A cache over `blobs` whose clock starts at [`CellVersion::ZERO`].
    pub fn new(blobs: Arc<dyn BlobStore>) -> Self {
        Self {
            blobs,
            clock: Arc::new(Mutex::new(Clock {
                version: CellVersion::ZERO,
                poisoned: false,
                reads_suspended: 0,
            })),
            published: Arc::new(tokio::sync::watch::Sender::new(CellVersion::ZERO)),
            stalls: Stalls::default(),
            forms_closed: false,
        }
    }

    /// This cache, kept apart from the main one when `forms_closed`: for a server that can't
    /// take form posts and bakes every form closed. Servers of both kinds may share a blob
    /// store, and a server changes kind when it is restarted with or without its secret, so
    /// neither may serve the other's pages. Each kind's regen loop keeps its own cache
    /// current; one left behind is floored at the head when a server starts on it again.
    pub(crate) fn for_forms_closed(mut self, forms_closed: bool) -> Self {
        self.forms_closed = forms_closed;
        self
    }

    /// Where `key` (or prefix) is in the blob store. Every access goes through here.
    fn place<'a>(&self, key: &'a BlobKey) -> Cow<'a, BlobKey> {
        match key.0.strip_prefix(CACHE_PREFIX) {
            Some(rest) if self.forms_closed => {
                Cow::Owned(BlobKey(format!("{FORMS_CLOSED_CACHE_PREFIX}{rest}")))
            }
            _ => Cow::Borrowed(key),
        }
    }

    fn clock(&self) -> MutexGuard<'_, Clock> {
        self.clock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// The blob store the cache lives in.
    pub fn blobs(&self) -> &Arc<dyn BlobStore> {
        &self.blobs
    }

    /// Start a request render: capture the tag its cache writes will carry.
    ///
    /// Take the ticket BEFORE reading anything the render bakes in, live handles included
    /// (the settings, taxonomy and author snapshots passed to the serve functions): the tag
    /// claims the render saw every change applied up to it. Once the regen loop has ended
    /// the ticket carries no tag, its fills write nothing and its reads find nothing (module
    /// docs, "A dead regen loop stops the fills and the reads").
    pub fn begin_render(&self) -> RenderTicket {
        let clock = self.clock();
        RenderTicket {
            cache: self.clone(),
            tag: (!clock.poisoned).then_some(clock.version),
        }
    }

    pub(crate) fn now(&self) -> CellVersion {
        self.clock().version
    }

    /// The health of the regen loop that keeps this cache current ([`crate::health`]). A
    /// cache no loop was ever started over reports [`RegenHealth::Healthy`].
    pub fn health(&self) -> RegenHealth {
        if self.clock().poisoned {
            RegenHealth::Ended
        } else if self.stalls.any() {
            RegenHealth::Stalled
        } else {
            RegenHealth::Healthy
        }
    }

    /// The stall counter the loop's retried steps report to ([`crate::health`]).
    pub(crate) fn stalls(&self) -> &Stalls {
        &self.stalls
    }

    /// Stop serving cached entries until the returned guard drops (module docs, "A dead
    /// regen loop stops the fills and the reads"). A rebuild holds it until its
    /// invalidation lands.
    pub(crate) fn suspend_reads(&self) -> ReadsSuspended {
        self.clock().reads_suspended += 1;
        ReadsSuspended {
            cache: self.clone(),
        }
    }

    /// Whether a cached entry may be served now.
    fn readable(&self) -> bool {
        let clock = self.clock();
        !clock.poisoned && clock.reads_suspended == 0
    }

    /// A guard for a running regen loop: dropping it, however the loop ends, poisons the
    /// clock (module docs, "A dead regen loop stops the fills").
    pub(crate) fn regen_running(&self) -> RegenRunning {
        RegenRunning {
            cache: self.clone(),
        }
    }

    fn poison(&self) {
        let mut clock = self.clock();
        if !clock.poisoned {
            clock.poisoned = true;
            tracing::error!(
                "the regen loop has ended: request renders are no longer written to the \
                 prerender cache, which nothing here can keep current any more",
            );
        }
    }

    /// Evict `key` at this instance's clock, for a request-path writer that knows a cached
    /// entry just went stale but not the commit that staled it (the admin recording a
    /// page move). Unlike a plain delete it never removes something newer, a regen
    /// tombstone included, and it refuses renders older than the clock. The regen loop's
    /// own eviction for that commit follows and supersedes it. It still evicts after the
    /// clock is poisoned: a tombstone can only hide bytes, never bring stale ones back.
    pub async fn evict_now(&self, key: &BlobKey) -> CoreResult<()> {
        self.blobs
            .put_versioned(&self.place(key), self.now(), CellWrite::Tombstone)
            .await
            .map(drop)
    }

    /// Raise the clock to `version` (never lower it).
    pub(crate) fn advance_to(&self, version: CellVersion) {
        let mut clock = self.clock();
        clock.version = clock.version.max(version);
        let now = clock.version;
        self.published.send_if_modified(|seen| {
            let raised = now > *seen;
            *seen = now;
            raised
        });
    }

    /// Wait until this instance's regen loop has fully applied commit `commit` (the
    /// clock reached it: module docs, "Versions"). From then on every read of the live
    /// handles the loop keeps and every render reflects that change, so a caller that made a
    /// write and learned its commit from the change feed can observe its effect without
    /// polling. The redirect table is not one of them: it is kept on its own feed, ahead of
    /// the loop ([`ServeEngine::run_regen`](crate::ServeEngine::run_regen)), and no render
    /// bakes it.
    pub async fn applied(&self, commit: u64) {
        let target = commit_version(commit);
        let mut seen = self.published.subscribe();
        // The sender lives as long as `self`, so the wait ends only when the clock does
        // reach the commit.
        let _ = seen.wait_for(|version| *version >= target).await;
    }

    /// The regen loop's write of `key` for commit `commit`.
    pub(crate) async fn write(&self, key: &BlobKey, commit: u64, bytes: Vec<u8>) -> CoreResult<()> {
        self.blobs
            .put_versioned(
                &self.place(key),
                commit_version(commit),
                CellWrite::Bytes(bytes),
            )
            .await
            .map(drop)
    }

    /// Evict `key` for commit `commit`: a tombstone no render older than the commit can
    /// replace.
    pub(crate) async fn evict(&self, key: &BlobKey, commit: u64) -> CoreResult<()> {
        self.blobs
            .put_versioned(
                &self.place(key),
                commit_version(commit),
                CellWrite::Tombstone,
            )
            .await
            .map(drop)
    }

    /// Evict every entry under `prefix` older than commit `commit`, including entries no
    /// one has written yet.
    pub(crate) async fn evict_prefix(&self, prefix: &BlobKey, commit: u64) -> CoreResult<()> {
        self.blobs
            .invalidate_prefix(
                &self.place(prefix),
                PrefixInvalidation::OlderThan(commit_version(commit)),
            )
            .await
            .map(drop)
    }

    /// Invalidate every entry that could predate the store's head commit `head`, returning
    /// the floor the clock must reach once the live state is reloaded (module docs,
    /// "Versions"). Read `head` after subscribing to the feed and before reloading.
    ///
    /// Entries at or above `(head, 0)` stay. If the cache or this instance's clock holds a
    /// version above `head`'s epochs, the whole cache is invalidated above it instead: the
    /// store either moved on since `head` was read (a peer applied a later commit), or went
    /// back (restored from an older backup), and those versions then name commits of a
    /// history that is gone (module docs, "Restoring the store"). Either way the returned
    /// floor is above [`head_ceiling`]`(head)`; [`passes_head`] tells which.
    pub(crate) async fn supersede_to_head(&self, head: u64) -> CoreResult<CellVersion> {
        let floor = commit_version(head);
        let ceiling = head_ceiling(head);
        let now = self.now();
        let how = if now > ceiling {
            PrefixInvalidation::Everything { newer_than: now }
        } else {
            PrefixInvalidation::OlderThanBounded {
                older_than: floor,
                ceiling,
            }
        };
        self.blobs
            .invalidate_prefix(&self.place(&BlobKey(CACHE_PREFIX.to_owned())), how)
            .await
    }

    /// Compact the cache's tombstones below `bound` (module docs, "Tombstone growth"), then
    /// move `bound` up to this instance's clock, for the next round.
    pub(crate) async fn compact(&self, bound: &mut CompactionBound) -> CoreResult<()> {
        let now = self.now();
        self.blobs
            .compact_tombstones(&self.place(&BlobKey(CACHE_PREFIX.to_owned())), bound.0)
            .await?;
        bound.0 = now;
        Ok(())
    }
}

/// The version below which the regen loop's next compaction removes tombstones: this
/// instance's clock at the previous compaction (module docs, "Tombstone growth"). Starts at
/// zero, so the first round removes nothing and only records the clock.
#[derive(Debug, Default)]
pub(crate) struct CompactionBound(CellVersion);

/// Held by a running regen loop; see [`PrerenderCache::regen_running`].
pub(crate) struct RegenRunning {
    cache: PrerenderCache,
}

impl Drop for RegenRunning {
    fn drop(&mut self) {
        self.cache.poison();
    }
}

/// Held by a rebuild that has not yet invalidated the cache; see
/// [`PrerenderCache::suspend_reads`].
pub(crate) struct ReadsSuspended {
    cache: PrerenderCache,
}

impl Drop for ReadsSuspended {
    fn drop(&mut self) {
        self.cache.clock().reads_suspended -= 1;
    }
}

/// One request render's handle on the cache, from [`PrerenderCache::begin_render`].
pub struct RenderTicket {
    cache: PrerenderCache,
    /// `None` once the regen loop has ended: the render is served, never cached.
    tag: Option<CellVersion>,
}

impl RenderTicket {
    /// Read a cache entry. A tombstoned entry is `NotFound`, like a missing one, and so is
    /// every entry while the cache may not be read: once the regen loop has ended, and
    /// while a rebuild has not yet invalidated it (module docs, "A dead regen loop stops
    /// the fills and the reads"). The caller renders from the store instead.
    pub async fn get(&self, key: &BlobKey) -> CoreResult<Vec<u8>> {
        if !self.cache.readable() {
            return Err(ferropress_core::error::CoreError::NotFound {
                type_name: "blob".into(),
                id: 0,
            });
        }
        self.cache.blobs.get(&self.cache.place(key)).await
    }

    /// Write a render through to the cache at this ticket's tag. Returns whether it was
    /// written: `false` means something at least as new was there, or the regen loop has
    /// ended (module docs, "A dead regen loop stops the fills and the reads"), and the
    /// render is served uncached.
    pub async fn fill(&self, key: &BlobKey, bytes: Vec<u8>) -> CoreResult<bool> {
        // Checked again here, not only at `begin_render`: a render in flight when the
        // loop died may have missed a commit no one will now apply.
        let Some(tag) = self.tag.filter(|_| !self.cache.clock().poisoned) else {
            return Ok(false);
        };
        self.cache
            .blobs
            .put_versioned(&self.cache.place(key), tag, CellWrite::Bytes(bytes))
            .await
    }

    /// The tag this ticket's writes carry, or `None` if it writes nothing.
    pub fn tag(&self) -> Option<CellVersion> {
        self.tag
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_commit_outranks_every_epoch_of_the_commit_before_it() {
        assert!(commit_version(8) > CellVersion(commit_version(7).0 | u128::from(u64::MAX)));
        assert_eq!(commit_version(0), CellVersion::ZERO);
    }

    #[test]
    fn the_clock_never_goes_back() {
        let dir = tempfile::tempdir().unwrap();
        let cache = PrerenderCache::new(Arc::new(ferropress_blob_localfs::LocalFsBlobStore::new(
            dir.path(),
        )));
        cache.advance_to(commit_version(5));
        cache.advance_to(commit_version(3));
        assert_eq!(cache.begin_render().tag(), Some(commit_version(5)));
        let clone = cache.clone();
        clone.advance_to(commit_version(9));
        assert_eq!(
            cache.begin_render().tag(),
            Some(commit_version(9)),
            "clones share the clock"
        );
    }

    #[tokio::test]
    async fn applied_wakes_once_the_clock_reaches_the_commit_and_not_before() {
        let dir = tempfile::tempdir().unwrap();
        let cache = PrerenderCache::new(Arc::new(ferropress_blob_localfs::LocalFsBlobStore::new(
            dir.path(),
        )));
        let waiter = tokio::spawn({
            let cache = cache.clone();
            async move { cache.applied(7).await }
        });
        cache.advance_to(commit_version(6));
        // Let the waiter observe commit 6; it must still be waiting.
        tokio::task::yield_now().await;
        assert!(
            !waiter.is_finished(),
            "commit 6 does not satisfy a wait for 7"
        );
        cache.advance_to(commit_version(7));
        waiter.await.expect("the waiter wakes at commit 7");
        // Already reached: returns at once.
        cache.applied(3).await;
    }

    /// A compaction removes only the tombstones older than the previous round's clock, so
    /// its floor spares a peer lagging less than a round: that peer still fills keys no
    /// tombstone covers, and is still refused where one stands.
    #[tokio::test]
    async fn compaction_spares_a_peer_lagging_less_than_a_round() {
        let dir = tempfile::tempdir().unwrap();
        let blobs: Arc<dyn BlobStore> =
            Arc::new(ferropress_blob_localfs::LocalFsBlobStore::new(dir.path()));
        let key = |name: &str| BlobKey(format!("{CACHE_PREFIX}/{name}.json"));
        let cache = PrerenderCache::new(Arc::clone(&blobs));
        let mut bound = CompactionBound::default();
        cache.evict(&key("old"), 4).await.unwrap();
        cache.advance_to(commit_version(5));
        cache.compact(&mut bound).await.unwrap();
        cache.evict(&key("new"), 9).await.unwrap();
        cache.advance_to(commit_version(9));
        cache.compact(&mut bound).await.unwrap();

        let peer = PrerenderCache::new(Arc::clone(&blobs));
        peer.advance_to(commit_version(6));
        let render = peer.begin_render();
        assert!(
            render.fill(&key("other"), b"fresh".to_vec()).await.unwrap(),
            "the floor rose only to the tombstone removed (4), below the peer's clock"
        );
        assert!(
            !render.fill(&key("new"), b"stale".to_vec()).await.unwrap(),
            "the tombstone of the latest round stays and refuses the peer"
        );
        let older = PrerenderCache::new(Arc::clone(&blobs));
        older.advance_to(commit_version(3));
        assert!(
            !older
                .begin_render()
                .fill(&key("old"), b"stale".to_vec())
                .await
                .unwrap(),
            "the removed tombstone's floor still refuses what it refused"
        );
    }

    #[tokio::test]
    async fn a_dead_regen_loop_stops_every_fill() {
        let dir = tempfile::tempdir().unwrap();
        let cache = PrerenderCache::new(Arc::new(ferropress_blob_localfs::LocalFsBlobStore::new(
            dir.path(),
        )));
        let key = BlobKey(format!("{CACHE_PREFIX}/page.json"));
        let running = cache.regen_running();
        let before = cache.begin_render();
        assert!(before.tag().is_some(), "a live loop's renders are tagged");
        drop(running);
        assert_eq!(
            cache.clone().begin_render().tag(),
            None,
            "clones see the poison"
        );
        assert!(
            !before.fill(&key, b"in flight".to_vec()).await.unwrap(),
            "a render already in flight when the loop died is not written either"
        );
        let after = cache.begin_render();
        assert!(!after.fill(&key, b"stale".to_vec()).await.unwrap());
        cache.advance_to(commit_version(3));
        assert_eq!(cache.begin_render().tag(), None, "poison is never cleared");
    }

    /// Entries cached while the loop ran may go stale once it is gone, so none is served:
    /// the read path renders from the store, and the cache reports the loop ended.
    #[tokio::test]
    async fn a_dead_regen_loop_stops_every_read_and_fails_health() {
        let dir = tempfile::tempdir().unwrap();
        let cache = PrerenderCache::new(Arc::new(ferropress_blob_localfs::LocalFsBlobStore::new(
            dir.path(),
        )));
        let key = BlobKey(format!("{CACHE_PREFIX}/page.json"));
        let running = cache.regen_running();
        let render = cache.begin_render();
        assert!(render.fill(&key, b"cached".to_vec()).await.unwrap());
        assert_eq!(render.get(&key).await.unwrap(), b"cached");
        assert_eq!(cache.health(), RegenHealth::Healthy);

        drop(running);
        assert!(
            matches!(
                render.get(&key).await,
                Err(ferropress_core::error::CoreError::NotFound { .. })
            ),
            "a ticket taken before the loop died reads nothing either"
        );
        assert!(cache.begin_render().get(&key).await.is_err());
        assert_eq!(cache.clone().health(), RegenHealth::Ended);
        assert!(
            cache.blobs().exists(&key).await.unwrap(),
            "the entry is still stored, only no longer served"
        );
    }

    /// A rebuild suspends reads until its invalidation lands, and only until then.
    #[tokio::test]
    async fn reads_are_suspended_while_held_and_resume_after() {
        let dir = tempfile::tempdir().unwrap();
        let cache = PrerenderCache::new(Arc::new(ferropress_blob_localfs::LocalFsBlobStore::new(
            dir.path(),
        )));
        let key = BlobKey(format!("{CACHE_PREFIX}/page.json"));
        let render = cache.begin_render();
        assert!(render.fill(&key, b"cached".to_vec()).await.unwrap());

        let suspended = cache.suspend_reads();
        assert!(render.get(&key).await.is_err(), "suspended");
        assert_eq!(
            cache.health(),
            RegenHealth::Healthy,
            "a rebuild is not a fault"
        );
        drop(suspended);
        assert_eq!(render.get(&key).await.unwrap(), b"cached");

        let first = cache.suspend_reads();
        let second = cache.suspend_reads();
        drop(first);
        assert!(
            render.get(&key).await.is_err(),
            "the other suspension holds"
        );
        drop(second);
        assert_eq!(render.get(&key).await.unwrap(), b"cached");
    }

    #[test]
    fn only_a_floor_above_the_heads_epochs_passes_it() {
        assert!(!passes_head(commit_version(7), 7));
        assert!(
            !passes_head(head_ceiling(7), 7),
            "a floor at the last epoch covers below it"
        );
        assert!(
            !passes_head(commit_version(8), 7),
            "covers up to (7, MAX), which names commit 7"
        );
        assert!(passes_head(CellVersion(commit_version(8).0 + 1), 7));
    }

    #[test]
    fn a_stalled_step_reports_the_loop_stalled_until_it_recovers() {
        let dir = tempfile::tempdir().unwrap();
        let cache = PrerenderCache::new(Arc::new(ferropress_blob_localfs::LocalFsBlobStore::new(
            dir.path(),
        )));
        let stall = cache.stalls().stall();
        assert_eq!(cache.clone().health(), RegenHealth::Stalled);
        drop(stall);
        assert_eq!(cache.health(), RegenHealth::Healthy);
    }
}
