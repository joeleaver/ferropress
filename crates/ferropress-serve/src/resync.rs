//! Full rebuild of the regen loop's derived state: at startup, and after a
//! change-feed gap.
//!
//! The regen loop keeps two kinds of state derived from the change feed: the
//! live in-memory handles the read path composes from (site settings + the
//! active theme, the author directory, nav menus, the content index, the
//! taxonomy set, the widget board) and the prerender cache. Both are maintained
//! incrementally, one change at a time, so both are only correct if the loop saw
//! every change since they were last built from the store. (The redirect table
//! and the media-alias table are kept beside the loop, each on its own feed, see
//! [`crate::redirect_feed`] and [`crate::media_alias_feed`]; startup opens each
//! feed and loads its table in the same order.)
//!
//!   * **Startup** ([`ServeEngine::start_regen`]): the feed is subscribed FIRST,
//!     then the store's head is read, every prerender cache entry older than it is
//!     invalidated, and every wired handle is reloaded. A write that lands after the subscription is in the feed; one
//!     that landed before it is in the reload. So nothing falls between the
//!     two: not a write in the window between a caller's initial handle load
//!     and the subscription, and not a write made while this instance was down
//!     (by another server sharing a remote store, or by an offline command),
//!     which a prerender cache surviving the restart would otherwise keep
//!     serving. Both backends take this same path.
//!   * **Gap** ([`ServeEngine::resync_all`]): when the store reports a gap
//!     ([`FeedEvent::Resync`](ferropress_core::FeedEvent)) the loop throws the
//!     incremental state away and rebuilds it the same way. Gap reports that
//!     are already queued behind the first are folded into that one rebuild
//!     ([`drain_queued`]), as are queued changes: everything queued was
//!     committed before the rebuild reads the store, so the rebuild reflects
//!     it. N queued reports cost one rebuild, not N.
//!
//! Both rebuild in the same order: read the store's head `h`, invalidate the cache
//! below `(h, 0)`, reload the handles, then move the cache clock to the floor the
//! invalidation returned (see [`PrerenderCache`]). A request render this instance
//! has in flight, or starts before the clock moves, carries the old clock: one
//! below the floor is refused, and one at or above it (the loop had already applied
//! `h`) reflects every commit up to `h`. Renders that start after the clock moves
//! read the reloaded handles. So the order leaves no window for a render of state
//! older than a commit the rebuild covers to be cached.

use std::time::Duration;

use futures_core::stream::BoxStream;

use super::*;
use crate::authors::{AuthorDirectory, load_author_directory};
use crate::cache::RegenRunning;
use crate::comment_counts::{CommentLedger, load_comment_counts};
use crate::content_index::{ContentIndex, load_content_index};
use crate::health::{ESCALATE_AFTER, Stall, Stalls};
use crate::imported_links::{ImportedLinks, load_imported_links};
use crate::media_alias_feed;
use crate::media_aliases::load_media_aliases;
use crate::menus::{MenuSet, load_menus};
use crate::redirect_feed;
use crate::redirects::load_redirects;
use crate::settings::{load_site_settings, load_theme_values};
use crate::taxonomies::{TaxonomySet, load_taxonomies};
use crate::widgets::{WidgetBoard, load_widget_board};
use ferropress_render_form::SiteSettings;

/// How long a gap rebuild waits between attempts at a step that failed: `first`, doubling
/// up to `max`. Set with [`ServeEngine::with_resync_backoff`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResyncBackoff {
    /// The delay after the first failure.
    pub first: Duration,
    /// The cap the doubling delay never exceeds.
    pub max: Duration,
}

impl Default for ResyncBackoff {
    /// 250ms doubling to 10s: quick to recover from a blip, gentle on a store that is down.
    fn default() -> Self {
        Self {
            first: Duration::from_millis(250),
            max: Duration::from_secs(10),
        }
    }
}

/// The regen loop's change feed, subscribed by [`ServeEngine::start_regen`]
/// before the state it keeps current was loaded. Consumed by
/// [`ServeEngine::run_regen`].
pub struct RegenFeed {
    pub(crate) stream: BoxStream<'static, FeedEvent>,
    /// The redirect table's own feed, when a redirect handle is wired
    /// ([`crate::redirect_feed`]).
    pub(crate) redirects: Option<BoxStream<'static, FeedEvent>>,
    /// The media-alias table's own feed, when a media-alias handle is wired
    /// ([`crate::media_alias_feed`]).
    pub(crate) media_aliases: Option<BoxStream<'static, FeedEvent>>,
    /// The site-file table's own feed, when a site-file handle is wired
    /// ([`crate::site_files`]).
    pub(crate) site_files: Option<BoxStream<'static, FeedEvent>>,
    /// Marks the loop running from the moment the feed exists: a feed dropped before
    /// [`run_regen`](ServeEngine::run_regen) ever polled it (its task aborted or never
    /// started) poisons the cache clock as a loop that ended does.
    pub(crate) running: RegenRunning,
}

/// Everything a rebuild reads, loaded before any of it is published so the
/// handles never mix a fresh value with one from before the gap.
struct Snapshot {
    settings: Option<SiteSettings>,
    /// Every stored theme option (`theme.<id>.<key>` → value), when a theme handle is wired.
    theme_values: Option<serde_json::Map<String, serde_json::Value>>,
    authors: Option<AuthorDirectory>,
    menus: Option<MenuSet>,
    content_index: Option<ContentIndex>,
    search_index: Option<crate::search::KeywordIndex>,
    comment_counts: Option<CommentLedger>,
    taxonomies: Option<TaxonomySet>,
    imported_links: Option<ImportedLinks>,
    widgets: Option<WidgetBoard>,
}

impl ServeEngine {
    /// Subscribe the regen loop's feed, then build every piece of feed-derived
    /// state from the store (module docs, "Startup"). Await it before the read
    /// path goes live, then hand the feed to [`run_regen`](Self::run_regen).
    /// Changes committed meanwhile wait in the feed and are applied on top of
    /// the rebuilt state.
    ///
    /// Unlike a gap rebuild this does not retry: a store or cache that cannot
    /// be read or invalidated at boot is a startup error, reported to the caller.
    pub async fn start_regen(&self) -> ferropress_core::error::Result<RegenFeed> {
        let stream = self.store.subscribe(SubscribeFilter::default()).await?;
        tracing::info!("serve regen loop subscribed to the change feed");
        // The redirect table's feed, then its load: a redirect committed in between is on
        // the feed (the same order as the loop's own feed and the snapshot below).
        let redirects = match &self.redirects {
            Some(handle) => {
                let feed = redirect_feed::subscribe(&self.store).await?;
                handle.set(load_redirects(&self.store).await?);
                Some(feed)
            }
            None => None,
        };
        // The media-alias table's feed, then its load, in the same order.
        let media_aliases = match &self.media_aliases {
            Some(handle) => {
                let feed = media_alias_feed::subscribe(&self.store).await?;
                handle.set(load_media_aliases(&self.store).await?);
                Some(feed)
            }
            None => None,
        };
        // The site-file table's feed, then its load, in the same order.
        let site_files = match &self.site_files {
            Some(handle) => {
                let feed = crate::site_files::subscribe(&self.store).await?;
                handle.set(crate::site_files::load_site_files(&self.store).await?);
                Some(feed)
            }
            None => None,
        };
        let suspended = self.cache.suspend_reads();
        let floor = self.supersede_cache().await?;
        drop(suspended);
        let snapshot = self.load_snapshot().await?;
        self.publish_snapshot(snapshot);
        // Every theme's stored live revision, as of after the subscription: a publish
        // committed before it is read here, and one after it arrives on the feed.
        if let Some(live) = &self.live_themes {
            live.refresh_all().await?;
        }
        self.cache.advance_to(floor);
        tracing::info!("prerender cache invalidated and live state reloaded after subscribing");
        Ok(RegenFeed {
            stream,
            redirects,
            media_aliases,
            site_files,
            running: self.cache.regen_running(),
        })
    }

    /// Rebuild every piece of feed-derived state from the store.
    ///
    /// Invalidates the whole prerender cache (every cached page may be stale: the
    /// gap could have hidden any write, and a cache miss just re-renders on demand
    /// from the store) and reloads each wired live handle. Only wired handles are
    /// read. The redirect and media-alias tables are not among them: each one's own
    /// feed reports its own gaps ([`crate::redirect_feed`], [`crate::media_alias_feed`]).
    /// Each step that fails is retried with capped exponential backoff until it
    /// succeeds: giving up would leave the site serving state from before the gap
    /// with nothing left to correct it, since no further event is
    /// owed for the changes that were missed. Changes that arrive meanwhile wait
    /// in the feed and are applied afterwards, on top of the rebuilt state.
    pub(crate) async fn resync_all(&self, reason: &str) {
        tracing::warn!(%reason, "change feed gap: rebuilding all derived state from the store");
        // Until the invalidation lands, a cached entry may be one the gap or a failed
        // eviction left stale: serve none (see `PrerenderCache`).
        let suspended = self.cache.suspend_reads();
        let floor = retry_until_ok(
            self.resync_backoff,
            self.cache.stalls(),
            "invalidating the prerender cache after a feed gap",
            || self.supersede_cache(),
        )
        .await;
        drop(suspended);
        let snapshot = retry_until_ok(
            self.resync_backoff,
            self.cache.stalls(),
            "reloading live state after a feed gap",
            || self.load_snapshot(),
        )
        .await;
        self.publish_snapshot(snapshot);
        // The gap may have hidden a publish or revert: serve every theme's live revision.
        if let Some(live) = &self.live_themes {
            retry_until_ok(
                self.resync_backoff,
                self.cache.stalls(),
                "reloading the stored theme revisions after a feed gap",
                || live.refresh_all(),
            )
            .await;
        }
        self.cache.advance_to(floor);
        tracing::info!("derived state rebuilt after the change feed gap");
    }

    /// Read the store's head, then invalidate every cache entry that could predate it
    /// (see [`PrerenderCache::supersede_to_head`]). Called after the feed is subscribed and
    /// before the live state is reloaded, so the reload reflects every commit up to the
    /// head and every later one arrives on the feed.
    async fn supersede_cache(
        &self,
    ) -> ferropress_core::error::Result<ferropress_core::ports::CellVersion> {
        let head = self.store.head_version().await?;
        let floor = self.cache.supersede_to_head(head).await?;
        if cache::passes_head(floor, head) {
            // Above the head read before: a peer may simply have applied a later commit
            // meanwhile. Only a version past the store's head as of now means it went back.
            let now = self.store.head_version().await?;
            if cache::passes_head(floor, now) {
                tracing::error!(
                    head = now,
                    floor = ?floor,
                    "the prerender cache holds versions above the store's head commit: the \
                     store went back (restored from an older backup?). The whole cache is \
                     invalidated, but this instance's regen writes stay refused until the \
                     store passes those versions; stop every instance and clear the cache's \
                     `prerender/` directory"
                );
            } else {
                tracing::info!(
                    head,
                    floor = ?floor,
                    "the store moved on while the cache was invalidated; the whole cache \
                     was invalidated above the newer commit"
                );
            }
        }
        Ok(floor)
    }

    async fn load_snapshot(&self) -> ferropress_core::error::Result<Snapshot> {
        let wants_settings = self.settings.is_some() || self.theme.is_some();
        Ok(Snapshot {
            settings: match wants_settings {
                true => Some(load_site_settings(&self.store).await?),
                false => None,
            },
            theme_values: match self.theme {
                Some(_) => Some(load_theme_values(&self.store).await?),
                None => None,
            },
            authors: match self.authors {
                Some(_) => Some(load_author_directory(&self.store).await?),
                None => None,
            },
            menus: match self.menus {
                Some(_) => Some(load_menus(&self.store).await?),
                None => None,
            },
            content_index: match self.content_index {
                Some(_) => Some(load_content_index(&self.store).await?),
                None => None,
            },
            search_index: match self.search_index {
                Some(_) => Some(crate::search::load_search_index(&self.store).await?),
                None => None,
            },
            comment_counts: match self.comment_counts {
                Some(_) => Some(load_comment_counts(&self.store).await?),
                None => None,
            },
            taxonomies: match self.taxonomies {
                Some(_) => Some(load_taxonomies(&self.store).await?),
                None => None,
            },
            imported_links: match self.imported_links {
                Some(_) => Some(load_imported_links(&self.store).await?),
                None => None,
            },
            widgets: match self.widgets {
                Some(_) => Some(load_widget_board(&self.store).await?),
                None => None,
            },
        })
    }

    fn publish_snapshot(&self, snapshot: Snapshot) {
        if let Some(next) = snapshot.settings {
            // Same order as the incremental `Setting` path: apply the theme and its
            // options by reference first, then hand the owned snapshot to the handle.
            if let (Some(theme), Some(values)) = (&self.theme, snapshot.theme_values) {
                theme.apply(&next.theme, values);
            }
            if let Some(handle) = &self.settings {
                handle.set(next);
            }
        }
        if let (Some(handle), Some(next)) = (&self.authors, snapshot.authors) {
            handle.set(next);
        }
        if let (Some(handle), Some(next)) = (&self.menus, snapshot.menus) {
            handle.set(next);
        }
        if let (Some(handle), Some(next)) = (&self.content_index, snapshot.content_index) {
            handle.set(next);
        }
        if let (Some(handle), Some(next)) = (&self.search_index, snapshot.search_index) {
            handle.set(next);
        }
        if let (Some(handle), Some(next)) = (&self.comment_counts, snapshot.comment_counts) {
            handle.set(next);
        }
        if let (Some(handle), Some(next)) = (&self.taxonomies, snapshot.taxonomies) {
            handle.set(next);
        }
        if let (Some(handle), Some(next)) = (&self.imported_links, snapshot.imported_links) {
            handle.set(next);
        }
        if let (Some(handle), Some(next)) = (&self.widgets, snapshot.widgets) {
            handle.set(next);
        }
    }
}

/// What [`drain_queued`] took off the feed.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Drained {
    /// Further gap reports (`Resync`) that were queued.
    pub(crate) resyncs: usize,
    /// Changes that were queued.
    pub(crate) changes: usize,
    /// The feed ended (the store is going away).
    pub(crate) ended: bool,
}

impl Drained {
    /// The rebuild's log reason: the first report's, plus what was folded in.
    pub(crate) fn reason(&self, first: &str) -> String {
        if self.resyncs == 0 && self.changes == 0 {
            return first.to_owned();
        }
        format!(
            "{first} (folded in: {} more queued gap reports, {} queued changes)",
            self.resyncs, self.changes
        )
    }
}

/// Take every event the feed has ALREADY queued, without waiting, so one
/// rebuild covers them all (module docs, "Gap"). Called with a gap report in
/// hand, right before the rebuild: each event taken was committed before the
/// rebuild reads the store, so dropping it loses nothing.
///
/// Each poll runs outside Tokio's cooperative budget: a feed backed by a Tokio
/// channel otherwise reports itself empty once the task's budget (128 polls)
/// is spent, which would leave the rest of a burst for further rebuilds.
pub(crate) fn drain_queued(stream: &mut BoxStream<'static, FeedEvent>) -> Drained {
    use futures_util::FutureExt;
    use tokio_stream::StreamExt;

    let mut drained = Drained::default();
    while let Some(next) = tokio::task::unconstrained(stream.next()).now_or_never() {
        match next {
            Some(FeedEvent::Resync { .. }) => drained.resyncs += 1,
            Some(FeedEvent::Change(_)) => drained.changes += 1,
            None => {
                drained.ended = true;
                break;
            }
        }
    }
    drained
}

/// Run `op` until it succeeds, sleeping with capped exponential backoff (`backoff`) between
/// failed attempts, each of which is logged with `what`.
///
/// Once [`ESCALATE_AFTER`] attempts in a row have failed, the step is escalated: one error
/// says so, and it counts in `stalls` (so the readiness probe reports the loop stalled, see
/// [`crate::health`]) until it succeeds, which is logged too.
pub(crate) async fn retry_until_ok<T, F, Fut>(
    backoff: ResyncBackoff,
    stalls: &Stalls,
    what: &str,
    mut op: F,
) -> T
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = ferropress_core::error::Result<T>>,
{
    let mut delay = backoff.first;
    let mut failures = 0u32;
    let mut stalled: Option<Stall> = None;
    loop {
        match op().await {
            Ok(value) => {
                if stalled.take().is_some() {
                    tracing::warn!(
                        failures,
                        "{what} succeeded after failing repeatedly; the regen loop is healthy again",
                    );
                }
                return value;
            }
            Err(e) => {
                failures = failures.saturating_add(1);
                tracing::error!(
                    error = %e,
                    retry_in_ms = delay.as_millis() as u64,
                    "{what} failed; retrying",
                );
                if failures == ESCALATE_AFTER {
                    tracing::error!(
                        failures,
                        "{what} keeps failing: the regen loop reports itself stalled (readiness \
                         probe failing) until it succeeds; the site's live state is behind the \
                         store meanwhile",
                    );
                    stalled = Some(stalls.stall());
                }
                tokio::time::sleep(delay).await;
                delay = (delay * 2).min(backoff.max);
            }
        }
    }
}

#[cfg(test)]
#[path = "resync_tests.rs"]
mod tests;
