//! The redirect table's own change feed, followed beside the regen loop rather than in it.
//!
//! The regen loop applies the change feed one change at a time, in commit order, and a
//! content change costs it several durable cache writes (its page, the feed, the sitemap,
//! the archives...). After a burst of content writes the loop can be seconds or minutes
//! behind the store. A `Redirect` change queued behind that burst used to wait for all of
//! it, so redirects committed right after a site was seeded answered 404 until the loop
//! caught up, however long that took.
//!
//! The redirect table needs none of that ordering. The HTTP read path consults it before
//! the prerender cache, and no render bakes it into anything cached, so the cache clock
//! makes no claim about it. So the table is kept by [`follow`], on its own subscription
//! filtered to `Redirect` rows, which [`ServeEngine::start_regen`] opens and
//! [`ServeEngine::run_regen`] follows on a task of its own while the loop runs. A redirect
//! is then served one table scan after its commit, whatever the loop is busy with.
//!
//! Each reload is a full scan, so whatever is already queued when one starts is folded
//! into it ([`drain_queued`]): every queued change was committed before the scan reads
//! the store. A burst of N redirect writes costs a handful of scans, not N. A gap report
//! ([`FeedEvent::Resync`]) is answered the same way, since a full reload is exactly what a
//! gap needs.
//!
//! Redirects can now run ahead of the content they point to. If a page is renamed `/a` →
//! `/b` while the loop is behind, `/a` 301s to `/b` at once, but `/b` can answer 404 until
//! the loop applies the page's own change and its new permalink resolves. It corrects
//! itself when the loop catches up, and it is the lesser fault: before, `/a` 404ed for
//! that whole time as well.
//!
//! The follower lives exactly as long as the loop. If its feed ends or its task panics
//! while the loop is still running, the table would freeze with nothing left to reload
//! it, so [`ServeEngine::run_regen`] ends with an error then ([`Following::ended`]), the
//! same way a dead loop is surfaced: the cache clock is poisoned and the caller sees the
//! loop exit.
//!
//! [`ServeEngine::start_regen`]: crate::ServeEngine::start_regen
//! [`ServeEngine::run_regen`]: crate::ServeEngine::run_regen

use std::sync::Arc;

use ferropress_core::REDIRECT_TYPE;
use ferropress_core::error::{CoreError, Result};
use ferropress_core::query::{FeedEvent, SubscribeFilter};
use ferropress_core::store::RhypeStore;
use ferropress_core::value::TypeName;
use futures_core::stream::BoxStream;

use crate::redirects::{RedirectHandle, load_redirects};
use crate::resync::{ResyncBackoff, drain_queued, retry_until_ok};

/// Subscribe to `Redirect` changes only. Open it BEFORE the boot load of the table, so a
/// redirect committed in between is on the feed.
pub(crate) async fn subscribe(
    store: &Arc<dyn RhypeStore>,
) -> Result<BoxStream<'static, FeedEvent>> {
    store
        .subscribe(SubscribeFilter {
            type_name: Some(TypeName::from(REDIRECT_TYPE)),
            ..SubscribeFilter::default()
        })
        .await
}

/// [`follow`] running on a task of its own, stopped when this is dropped.
pub(crate) struct Following(tokio::task::JoinHandle<()>);

impl Following {
    /// Spawn [`follow`] over `stream`.
    pub(crate) fn spawn(
        store: Arc<dyn RhypeStore>,
        handle: RedirectHandle,
        stream: BoxStream<'static, FeedEvent>,
        backoff: ResyncBackoff,
    ) -> Self {
        Self(tokio::spawn(async move {
            follow(&store, &handle, stream, backoff).await;
        }))
    }
}

impl Following {
    /// Wait for the follower to stop: its feed ended or its task panicked. Either way
    /// nothing reloads the redirect table any more, so this is reported as an error for the
    /// regen loop to end with. The follower never stops of its own accord otherwise.
    pub(crate) async fn ended(&mut self) -> CoreError {
        match (&mut self.0).await {
            Ok(()) => CoreError::Unavailable(
                "the redirect change feed ended; the redirect table is no longer kept current"
                    .to_owned(),
            ),
            Err(e) => CoreError::Unavailable(format!(
                "the redirect table's feed follower stopped ({e}); the redirect table is no \
                 longer kept current"
            )),
        }
    }
}

impl Drop for Following {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// Keep `handle` current from `stream` (opened by [`subscribe`]) until the stream ends
/// (which [`Following::ended`] reports as an error):
/// on each event, fold in everything already queued and reload the whole table. A reload
/// that fails is retried with `backoff` until it succeeds: no later event is owed for the
/// changes it would have picked up.
pub(crate) async fn follow(
    store: &Arc<dyn RhypeStore>,
    handle: &RedirectHandle,
    mut stream: BoxStream<'static, FeedEvent>,
    backoff: ResyncBackoff,
) {
    use tokio_stream::StreamExt;

    while let Some(event) = stream.next().await {
        if let FeedEvent::Resync { reason } = &event {
            tracing::warn!(%reason, "redirect feed gap: reloading the redirect table");
        }
        let queued = drain_queued(&mut stream);
        let table = retry_until_ok(backoff, "reloading the redirect table", || {
            load_redirects(store)
        })
        .await;
        handle.set(table);
        tracing::debug!(
            folded_in = queued.changes + queued.resyncs,
            "reloaded the redirect table from its change feed",
        );
        if queued.ended {
            break;
        }
    }
    tracing::warn!("redirect change feed ended");
}
