//! Full rebuild of the regen loop's derived state: at startup, and after a
//! change-feed gap.
//!
//! The regen loop keeps two kinds of state derived from the change feed: the
//! live in-memory handles the read path composes from (site settings + the
//! active theme, the author directory, redirects, nav menus, the content index,
//! the taxonomy set) and the prerender cache. Both are maintained incrementally,
//! one change at a time, so both are only correct if the loop saw every change
//! since they were last built from the store.
//!
//!   * **Startup** ([`ServeEngine::start_regen`]): the feed is subscribed FIRST,
//!     then every wired handle is reloaded and the whole prerender cache is
//!     dropped. A write that lands after the subscription is in the feed; one
//!     that landed before it is in the reload. So nothing falls between the
//!     two: not a write in the window between a caller's initial handle load
//!     and the subscription, and not a write made while this instance was down
//!     (by another server sharing a remote store, or by an offline command),
//!     which a prerender cache surviving the restart would otherwise keep
//!     serving. Both backends take this same path.
//!   * **Gap** ([`ServeEngine::resync_all`]): when the store reports a gap
//!     ([`FeedEvent::Resync`](ferropress_core::FeedEvent)) the loop throws the
//!     incremental state away and rebuilds it the same way.

use std::time::Duration;

use futures_core::stream::BoxStream;

use super::*;
use crate::authors::{AuthorDirectory, load_author_directory};
use crate::content_index::{ContentIndex, load_content_index};
use crate::menus::{MenuSet, load_menus};
use crate::redirects::{RedirectMap, load_redirects};
use crate::settings::load_site_settings;
use crate::taxonomies::{TaxonomySet, load_taxonomies};
use ferropress_render_form::SiteSettings;

/// First retry delay when a rebuild step fails; doubles up to [`RESYNC_MAX_BACKOFF`].
const RESYNC_FIRST_BACKOFF: Duration = Duration::from_millis(250);
/// Cap on the retry delay between rebuild attempts.
const RESYNC_MAX_BACKOFF: Duration = Duration::from_secs(10);

/// The regen loop's change feed, subscribed by [`ServeEngine::start_regen`]
/// before the state it keeps current was loaded. Consumed by
/// [`ServeEngine::run_regen`].
pub struct RegenFeed {
    pub(crate) stream: BoxStream<'static, FeedEvent>,
}

/// Everything a rebuild reads, loaded before any of it is published so the
/// handles never mix a fresh value with one from before the gap.
struct Snapshot {
    settings: Option<SiteSettings>,
    authors: Option<AuthorDirectory>,
    redirects: Option<RedirectMap>,
    menus: Option<MenuSet>,
    content_index: Option<ContentIndex>,
    taxonomies: Option<TaxonomySet>,
}

impl ServeEngine {
    /// Subscribe the regen loop's feed, then build every piece of feed-derived
    /// state from the store (module docs, "Startup"). Await it before the read
    /// path goes live, then hand the feed to [`run_regen`](Self::run_regen).
    /// Changes committed meanwhile wait in the feed and are applied on top of
    /// the rebuilt state.
    ///
    /// Unlike a gap rebuild this does not retry: a store or cache that cannot
    /// be read or cleared at boot is a startup error, reported to the caller.
    pub async fn start_regen(&self) -> ferropress_core::error::Result<RegenFeed> {
        let stream = self.store.subscribe(SubscribeFilter::default()).await?;
        tracing::info!("serve regen loop subscribed to the change feed");
        let snapshot = self.load_snapshot().await?;
        self.publish_snapshot(snapshot);
        self.blobs
            .delete_prefix(&BlobKey(CACHE_PREFIX.to_owned()))
            .await?;
        tracing::info!("live state reloaded and prerender cache dropped after subscribing");
        Ok(RegenFeed { stream })
    }

    /// Rebuild every piece of feed-derived state from the store.
    ///
    /// Reloads each wired live handle and drops the whole prerender cache (every
    /// cached page may be stale: the gap could have hidden any write, and a cache
    /// miss just re-renders on demand from the store). Only wired handles are
    /// read. Each step that fails is retried with capped exponential backoff
    /// until it succeeds: giving up would leave the site serving state from
    /// before the gap with nothing left to correct it, since no further event is
    /// owed for the changes that were missed. Changes that arrive meanwhile wait
    /// in the feed and are applied afterwards, on top of the rebuilt state.
    pub(crate) async fn resync_all(&self, reason: &str) {
        tracing::warn!(%reason, "change feed gap: rebuilding all derived state from the store");
        let snapshot = retry_until_ok("reloading live state after a feed gap", || {
            self.load_snapshot()
        })
        .await;
        self.publish_snapshot(snapshot);
        let prefix = BlobKey(CACHE_PREFIX.to_owned());
        retry_until_ok("dropping the prerender cache after a feed gap", || {
            self.blobs.delete_prefix(&prefix)
        })
        .await;
        tracing::info!("derived state rebuilt after the change feed gap");
    }

    async fn load_snapshot(&self) -> ferropress_core::error::Result<Snapshot> {
        let wants_settings = self.settings.is_some() || self.theme.is_some();
        Ok(Snapshot {
            settings: match wants_settings {
                true => Some(load_site_settings(&self.store).await?),
                false => None,
            },
            authors: match self.authors {
                Some(_) => Some(load_author_directory(&self.store).await?),
                None => None,
            },
            redirects: match self.redirects {
                Some(_) => Some(load_redirects(&self.store).await?),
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
            taxonomies: match self.taxonomies {
                Some(_) => Some(load_taxonomies(&self.store).await?),
                None => None,
            },
        })
    }

    fn publish_snapshot(&self, snapshot: Snapshot) {
        if let Some(next) = snapshot.settings {
            // Same order as the incremental `Setting` path: swap the theme by
            // reference first, then hand the owned snapshot to the handle.
            if let Some(theme) = &self.theme {
                theme.swap_to(&next.theme);
            }
            if let Some(handle) = &self.settings {
                handle.set(next);
            }
        }
        if let (Some(handle), Some(next)) = (&self.authors, snapshot.authors) {
            handle.set(next);
        }
        if let (Some(handle), Some(next)) = (&self.redirects, snapshot.redirects) {
            handle.set(next);
        }
        if let (Some(handle), Some(next)) = (&self.menus, snapshot.menus) {
            handle.set(next);
        }
        if let (Some(handle), Some(next)) = (&self.content_index, snapshot.content_index) {
            handle.set(next);
        }
        if let (Some(handle), Some(next)) = (&self.taxonomies, snapshot.taxonomies) {
            handle.set(next);
        }
    }
}

/// Run `op` until it succeeds, sleeping with capped exponential backoff
/// ([`RESYNC_FIRST_BACKOFF`] doubling to [`RESYNC_MAX_BACKOFF`]) between failed
/// attempts, each of which is logged with `what`.
async fn retry_until_ok<T, F, Fut>(what: &str, mut op: F) -> T
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = ferropress_core::error::Result<T>>,
{
    let mut backoff = RESYNC_FIRST_BACKOFF;
    loop {
        match op().await {
            Ok(value) => return value,
            Err(e) => {
                tracing::error!(
                    error = %e,
                    retry_in_ms = backoff.as_millis() as u64,
                    "{what} failed; retrying",
                );
                tokio::time::sleep(backoff).await;
                backoff = (backoff * 2).min(RESYNC_MAX_BACKOFF);
            }
        }
    }
}

#[cfg(test)]
#[path = "resync_tests.rs"]
mod tests;
