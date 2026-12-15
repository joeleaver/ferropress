//! A live table kept current by reloading it whole off a change feed of its own: the redirect
//! table ([`crate::redirect_feed`]) and the site-file table ([`crate::site_files`]).
//!
//! Each such table is low-volume and read by the HTTP path before the prerender cache, and no
//! render bakes it into anything cached, so it needs none of the regen loop's ordering. It is
//! followed on a task of its own beside the loop ([`crate::feed_follower`]), and served one
//! table scan after its commit, whatever the loop is busy with.
//!
//! Each reload is a full scan, so whatever is already queued when one starts is folded into
//! it ([`drain_queued`]): every queued change was committed before the scan reads the store.
//! A burst of N writes costs a handful of scans, not N. A gap report ([`FeedEvent::Resync`])
//! is answered the same way, since a full reload is exactly what a gap needs.

use std::future::Future;
use std::sync::Arc;

use ferropress_core::error::Result;
use ferropress_core::query::{FeedEvent, SubscribeFilter};
use ferropress_core::store::RhypeStore;
use ferropress_core::value::TypeName;
use futures_core::stream::BoxStream;

use crate::health::Stalls;
use crate::resync::{ResyncBackoff, drain_queued, retry_until_ok};

/// Subscribe to changes of `type_name` only. Open it BEFORE the boot load of the table, so a
/// row committed in between is on the feed.
pub(crate) async fn subscribe(
    store: &Arc<dyn RhypeStore>,
    type_name: &str,
) -> Result<BoxStream<'static, FeedEvent>> {
    store
        .subscribe(SubscribeFilter {
            type_name: Some(TypeName::from(type_name)),
            ..SubscribeFilter::default()
        })
        .await
}

/// Keep a table current from `stream` until the stream ends: on each event, fold in
/// everything already queued, `load` the whole table and `set` it. A load that fails is
/// retried with `backoff` until it succeeds: no later event is owed for the changes it would
/// have picked up. `table` names it in the logs ("the redirect table").
pub(crate) async fn follow<T, L, Fut, S>(
    table: &'static str,
    mut stream: BoxStream<'static, FeedEvent>,
    backoff: ResyncBackoff,
    stalls: &Stalls,
    mut load: L,
    set: S,
) where
    L: FnMut() -> Fut,
    Fut: Future<Output = Result<T>>,
    S: Fn(T),
{
    use tokio_stream::StreamExt;

    let reloading = format!("reloading {table}");
    while let Some(event) = stream.next().await {
        if let FeedEvent::Resync { reason } = &event {
            tracing::warn!(%reason, "{table}'s feed reported a gap: reloading it");
        }
        let queued = drain_queued(&mut stream);
        let loaded = retry_until_ok(backoff, stalls, &reloading, &mut load).await;
        set(loaded);
        tracing::debug!(
            folded_in = queued.changes + queued.resyncs,
            "reloaded {table} from its change feed",
        );
        if queued.ended {
            break;
        }
    }
    tracing::warn!("{table}'s change feed ended");
}
