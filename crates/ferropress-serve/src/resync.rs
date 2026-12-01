//! Full rebuild of the regen loop's derived state after a change-feed gap.
//!
//! The regen loop keeps two kinds of state derived from the change feed: the
//! live in-memory handles the read path composes from (site settings + the
//! active theme, the author directory, redirects, nav menus, the content index,
//! the taxonomy set) and the prerender cache. Both are maintained incrementally,
//! one change at a time, so both are only correct if the loop saw every change.
//! When the store reports a gap ([`FeedEvent::Resync`](ferropress_core::FeedEvent))
//! the loop calls [`ServeEngine::resync_all`], which throws the incremental state
//! away and rebuilds it from the store.

use std::time::Duration;

use super::*;
use crate::authors::{AuthorDirectory, load_author_directory};
use crate::content_index::{ContentIndex, load_content_index};
use crate::menus::{MenuSet, load_menus};
use crate::redirects::{RedirectMap, load_redirects};
use crate::settings::load_site_settings;
use crate::taxonomies::{TaxonomySet, load_taxonomies};
use ferropress_render_form::SiteSettings;

/// First retry delay when a rebuild read fails; doubles up to [`RESYNC_MAX_BACKOFF`].
const RESYNC_FIRST_BACKOFF: Duration = Duration::from_millis(250);
/// Cap on the retry delay between rebuild attempts.
const RESYNC_MAX_BACKOFF: Duration = Duration::from_secs(10);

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
    /// Rebuild every piece of feed-derived state from the store.
    ///
    /// Reloads each wired live handle and drops the whole prerender cache (every
    /// cached page may be stale: the gap could have hidden any write, and a cache
    /// miss just re-renders on demand from the store). Only wired handles are
    /// read. If a read fails the rebuild retries with capped exponential backoff
    /// until it succeeds: giving up would leave the site serving state from before
    /// the gap with nothing left to correct it, since no further event is owed for
    /// the changes that were missed. Changes that arrive meanwhile wait in the
    /// feed and are applied afterwards, on top of the rebuilt state.
    pub(crate) async fn resync_all(&self, reason: &str) {
        tracing::warn!(%reason, "change feed gap: rebuilding all derived state from the store");
        let mut backoff = RESYNC_FIRST_BACKOFF;
        let snapshot = loop {
            match self.load_snapshot().await {
                Ok(snapshot) => break snapshot,
                Err(e) => {
                    tracing::error!(
                        error = %e,
                        retry_in_ms = backoff.as_millis() as u64,
                        "rebuilding derived state after a feed gap failed; retrying",
                    );
                    tokio::time::sleep(backoff).await;
                    backoff = (backoff * 2).min(RESYNC_MAX_BACKOFF);
                }
            }
        };
        self.publish_snapshot(snapshot);
        self.clear_prerender_cache().await;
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

    /// Drop every prerendered page. A failure is logged: the cache is
    /// best-effort here as on every other eviction path, and a page that could
    /// not be dropped is still re-rendered by the next change that touches it.
    async fn clear_prerender_cache(&self) {
        let prefix = BlobKey(CACHE_PREFIX.to_owned());
        if let Err(e) = self.blobs.delete_prefix(&prefix).await {
            tracing::error!(
                error = %e,
                "dropping the prerender cache after a feed gap failed; cached pages may be stale",
            );
        }
    }
}

#[cfg(test)]
#[path = "resync_tests.rs"]
mod tests;
