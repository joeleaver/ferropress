//! The media-alias table's own change feed, followed beside the regen loop rather than in it.
//!
//! An importer migrating a site writes its media aliases (one per old upload path, ~3k for a
//! mid-sized blog) right after its posts and pages. The regen loop applies the change feed
//! one change at a time, in commit order, and each content change costs it several durable
//! cache writes, so after such a burst it can be seconds or minutes behind the store. An
//! alias applied inside the loop would wait for all of that, and every old link would answer
//! 404 meanwhile. The redirect table had exactly this fault ([`crate::redirect_feed`]).
//!
//! The alias table needs none of the loop's ordering: the HTTP read path consults it only
//! once nothing else answers a path, and no render bakes it into anything cached. So it is
//! kept by [`follow`], on its own subscription ([`subscribe`]): `MediaAlias` changes, plus
//! `Media` deletes (an item's aliases go with it by the relation's cascade, and the delete
//! drops its paths whichever event arrives first). [`ServeEngine::start_regen`] opens it
//! before loading the table, and [`ServeEngine::run_regen`] follows it on a task of its own
//! ([`crate::feed_follower`]) while the loop runs.
//!
//! Unlike the redirect table, each change is applied in place
//! ([`MediaAliasHandle::apply_change`]: a few point reads, never a scan), because a reload
//! per change would be quadratic in an import. A gap report ([`FeedEvent::Resync`]), or a
//! change that could not be applied, rebuilds the table from the store, folding in whatever
//! is already queued: every queued change was committed before the rebuild reads the store.
//!
//! The follower lives exactly as long as the loop; if its feed ends, the loop ends with an
//! error ([`crate::feed_follower`]).
//!
//! [`ServeEngine::start_regen`]: crate::ServeEngine::start_regen
//! [`ServeEngine::run_regen`]: crate::ServeEngine::run_regen

use std::sync::Arc;

use ferropress_core::error::Result;
use ferropress_core::query::{ChangeKind, FeedEvent, SubscribeFilter};
use ferropress_core::store::RhypeStore;
use ferropress_core::value::TypeName;
use ferropress_core::{MEDIA_ALIAS_TYPE, MEDIA_TYPE};
use futures_core::stream::BoxStream;

use crate::feed_follower::Following;
use crate::health::Stalls;
use crate::media_aliases::{MediaAliasHandle, load_media_aliases};
use crate::resync::{ResyncBackoff, drain_queued, retry_until_ok};

/// Subscribe to `MediaAlias` changes and `Media` deletes, as one stream. Open it BEFORE the
/// boot load of the table, so a change committed in between is on the feed.
///
/// The stream ends as soon as either subscription ends: a table that followed only one of
/// them would go stale without anything noticing.
pub(crate) async fn subscribe(
    store: &Arc<dyn RhypeStore>,
) -> Result<BoxStream<'static, FeedEvent>> {
    let aliases = store
        .subscribe(SubscribeFilter {
            type_name: Some(TypeName::from(MEDIA_ALIAS_TYPE)),
            ..SubscribeFilter::default()
        })
        .await?;
    let media_deletes = store
        .subscribe(SubscribeFilter {
            type_name: Some(TypeName::from(MEDIA_TYPE)),
            kinds: vec![ChangeKind::Delete],
            ..SubscribeFilter::default()
        })
        .await?;
    Ok(merge_until_either_ends(aliases, media_deletes))
}

/// Interleave `a` and `b`, ending when the first of them ends.
fn merge_until_either_ends(
    a: BoxStream<'static, FeedEvent>,
    b: BoxStream<'static, FeedEvent>,
) -> BoxStream<'static, FeedEvent> {
    use tokio_stream::StreamExt;

    // Each side yields `Some(event)`, then one `None` when it ends; the merge stops at the
    // first `None`.
    let a = a.map(Some).chain(tokio_stream::once(None));
    let b = b.map(Some).chain(tokio_stream::once(None));
    Box::pin(a.merge(b).map_while(|event| event))
}

/// [`follow`] running on a task of its own, stopped when it is dropped.
pub(crate) fn spawn(
    store: Arc<dyn RhypeStore>,
    handle: MediaAliasHandle,
    stream: BoxStream<'static, FeedEvent>,
    backoff: ResyncBackoff,
    stalls: Stalls,
) -> Following {
    Following::spawn("the media-alias table", async move {
        follow(&store, &handle, stream, backoff, &stalls).await;
    })
}

/// Keep `handle` current from `stream` (opened by [`subscribe`]) until the stream ends
/// (which [`Following::ended`] reports as an error): apply each change in place; on a gap
/// report, or a change that could not be applied, fold in everything already queued and
/// rebuild the whole table. A rebuild that fails is retried with `backoff` until it
/// succeeds: no later event is owed for the changes it would have picked up.
pub(crate) async fn follow(
    store: &Arc<dyn RhypeStore>,
    handle: &MediaAliasHandle,
    mut stream: BoxStream<'static, FeedEvent>,
    backoff: ResyncBackoff,
    stalls: &Stalls,
) {
    use tokio_stream::StreamExt;

    while let Some(event) = stream.next().await {
        match event {
            FeedEvent::Change(change) => match handle.apply_change(store, &change).await {
                Ok(_) => continue,
                Err(e) => tracing::error!(
                    version = change.version,
                    object_id = change.object_id.0,
                    error = %e,
                    "applying a media-alias change failed; rebuilding the alias table",
                ),
            },
            FeedEvent::Resync { reason } => {
                tracing::warn!(%reason, "media-alias feed gap: rebuilding the alias table");
            }
        }
        let queued = drain_queued(&mut stream);
        let table = retry_until_ok(backoff, stalls, "rebuilding the media-alias table", || {
            load_media_aliases(store)
        })
        .await;
        handle.set(table);
        tracing::debug!(
            folded_in = queued.changes + queued.resyncs,
            "rebuilt the media-alias table from the store",
        );
        if queued.ended {
            break;
        }
    }
    tracing::warn!("media-alias change feed ended");
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio_stream::StreamExt;
    use tokio_stream::wrappers::UnboundedReceiverStream;

    fn gap(reason: &str) -> FeedEvent {
        FeedEvent::Resync {
            reason: reason.to_owned(),
        }
    }

    /// The table follows two subscriptions. If either ends, the merged feed must end too,
    /// so the follower stops and the regen loop reports it, rather than the table silently
    /// following only half of what keeps it current.
    #[tokio::test]
    async fn the_merged_feed_ends_when_either_subscription_ends() {
        for close_first in [true, false] {
            let (a_tx, a_rx) = tokio::sync::mpsc::unbounded_channel();
            let (b_tx, b_rx) = tokio::sync::mpsc::unbounded_channel();
            let mut merged = merge_until_either_ends(
                Box::pin(UnboundedReceiverStream::new(a_rx)),
                Box::pin(UnboundedReceiverStream::new(b_rx)),
            );
            a_tx.send(gap("a")).expect("send");
            b_tx.send(gap("b")).expect("send");
            let mut seen = 0;
            for _ in 0..2 {
                assert!(merged.next().await.is_some());
                seen += 1;
            }
            assert_eq!(seen, 2, "both subscriptions' events are delivered");
            // One side ends while the other stays open.
            let _open = if close_first {
                drop(a_tx);
                b_tx
            } else {
                drop(b_tx);
                a_tx
            };
            let next = tokio::time::timeout(std::time::Duration::from_secs(5), merged.next())
                .await
                .expect("the merged feed must end, not wait on the open side");
            assert!(next.is_none());
        }
    }
}
