//! The remote change feed: a subscription that survives the server.
//!
//! rhypedb dedicates one connection to each subscription and ends the stream
//! when that connection fails. Ferropress's feed consumers (the regen loop, the
//! hook bridge) must instead see a feed that never ends while the store lives,
//! and must be TOLD when changes may have been missed. So `subscribe` spawns a
//! task that owns the rhypedb subscription and forwards into the returned
//! stream:
//!
//!   * a change becomes [`FeedEvent::Change`] (`exclude_origin` is applied by the
//!     client on receipt; the wire filter carries the rest);
//!   * the server's `Lagged` notice (its per-subscription buffer overflowed)
//!     becomes [`FeedEvent::Resync`];
//!   * an undecodable event (the connection's framing is intact, one event was
//!     lost) becomes `Resync`;
//!   * a connection error or end of stream: redial with exponential backoff
//!     (bounded per step by [`RemoteOptions::reconnect_max`]), resubscribe,
//!     then emit `Resync` — events committed while disconnected were missed.
//!
//! The task ends only when the consumer drops the stream or the store is
//! dropped (the store's `alive` channel closes), which ends the stream.
//!
//! [`RemoteOptions::reconnect_max`]: crate::RemoteOptions::reconnect_max

use std::sync::Arc;
use std::time::Duration;

use futures_core::stream::BoxStream;
use rhypedb_client::{AsyncSubscription, Error as ClientError, Notification, SubscriptionFilter};
use tokio::sync::{mpsc, watch};

use ferropress_core::error::Result;
use ferropress_core::query::{FeedEvent, SubscribeFilter};

use crate::conn::AsyncPool;
use crate::convert::{from_notification, to_subscription_filter};
use crate::{RemoteOptions, RemoteStore};

/// Open a subscription and return its never-ending (while the store lives)
/// stream. The first subscribe happens before this returns, exactly like the
/// embedded hub registration: every change committed after `subscribe` returns
/// is delivered. Failing that first subscribe is an error (the server is
/// unreachable right now), not a deferred `Resync`.
pub(crate) async fn open(
    store: &RemoteStore,
    filter: SubscribeFilter,
) -> Result<BoxStream<'static, FeedEvent>> {
    let filter = to_subscription_filter(filter);
    let pool = Arc::clone(store.pool());
    let sub = subscribe_once(&pool, &filter).await?;
    let (tx, rx) = mpsc::unbounded_channel();
    let task = Feed {
        pool,
        filter,
        opts: store.opts.clone(),
        alive: store.alive.subscribe(),
        tx,
    };
    tokio::spawn(task.run(sub));
    Ok(Box::pin(Receiver(rx)))
}

async fn subscribe_once(
    pool: &AsyncPool,
    filter: &SubscriptionFilter,
) -> Result<AsyncSubscription> {
    let client = pool.dial().await?;
    client
        .subscribe(filter.clone())
        .await
        .map_err(|e| crate::error::Failure::from_client(e).into_core(pool.addr()))
}

struct Feed {
    pool: Arc<AsyncPool>,
    filter: SubscriptionFilter,
    opts: RemoteOptions,
    alive: watch::Receiver<()>,
    tx: mpsc::UnboundedSender<FeedEvent>,
}

/// Why the inner read loop stopped.
enum Stop {
    /// The consumer or the store went away: end the task.
    Shutdown,
    /// The subscription failed: reconnect.
    Lost(String),
}

impl Feed {
    async fn run(mut self, mut sub: AsyncSubscription) {
        loop {
            let reason = match self.pump(&mut sub).await {
                Stop::Shutdown => return,
                Stop::Lost(reason) => reason,
            };
            tracing::warn!(addr = %self.pool.addr(), %reason, "change feed lost; reconnecting");
            sub = match self.reconnect().await {
                Some(s) => s,
                None => return,
            };
            let resync = FeedEvent::Resync {
                reason: format!("change feed reconnected after: {reason}"),
            };
            if self.tx.send(resync).is_err() {
                return;
            }
        }
    }

    /// Forward events until the subscription fails or we are shut down.
    async fn pump(&mut self, sub: &mut AsyncSubscription) -> Stop {
        loop {
            let next = tokio::select! {
                n = sub.next_event() => n,
                _ = self.alive.changed() => return Stop::Shutdown,
                _ = self.tx.closed() => return Stop::Shutdown,
            };
            let event = match classify(next) {
                Ok(event) => event,
                Err(reason) => return Stop::Lost(reason),
            };
            if self.tx.send(event).is_err() {
                return Stop::Shutdown;
            }
        }
    }

    /// Redial and resubscribe with capped exponential backoff, forever, until it
    /// works (`Some`) or we are shut down (`None`).
    async fn reconnect(&mut self) -> Option<AsyncSubscription> {
        let mut delay: Duration = self.opts.reconnect_initial;
        loop {
            tokio::select! {
                _ = tokio::time::sleep(delay) => {}
                _ = self.alive.changed() => return None,
                _ = self.tx.closed() => return None,
            }
            match subscribe_once(&self.pool, &self.filter).await {
                Ok(sub) => return Some(sub),
                Err(e) => {
                    tracing::warn!(addr = %self.pool.addr(), error = %e, ?delay, "change feed resubscribe failed");
                    delay = (delay * 2).min(self.opts.reconnect_max);
                }
            }
        }
    }
}

/// What one read from the subscription means for the feed: an event to forward,
/// or (`Err`) the subscription is lost and must be redialled, with the reason.
fn classify(
    next: std::result::Result<Notification, ClientError>,
) -> std::result::Result<FeedEvent, String> {
    match next {
        Ok(Notification::Change(c)) => Ok(FeedEvent::Change(from_notification(c))),
        Ok(Notification::Lagged) => Ok(FeedEvent::Resync {
            reason: "the server dropped events for this lagging subscriber".to_owned(),
        }),
        // A malformed event payload: the framing is intact and the
        // subscription live, but that one change is lost.
        Err(ClientError::Deserialize(e)) => Ok(FeedEvent::Resync {
            reason: format!("an undecodable change event was dropped: {e}"),
        }),
        Err(e) => Err(e.to_string()),
    }
}

/// The stream handed to the consumer. Dropping it closes the channel, which the
/// task observes (`tx.closed()`) and exits, closing the subscription connection
/// (the server treats that as an implicit unsubscribe).
struct Receiver(mpsc::UnboundedReceiver<FeedEvent>);

impl futures_core::Stream for Receiver {
    type Item = FeedEvent;

    fn poll_next(
        self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<FeedEvent>> {
        self.get_mut().0.poll_recv(cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Lag is not reproducible end to end on demand (the server's per-connection
    /// buffer must overflow), so its mapping is pinned here; reconnects are
    /// covered against a real server by the conformance suite.
    #[test]
    fn a_lagged_notice_becomes_resync() {
        assert!(matches!(
            classify(Ok(Notification::Lagged)),
            Ok(FeedEvent::Resync { .. })
        ));
    }

    #[test]
    fn an_undecodable_event_becomes_resync_without_reconnecting() {
        assert!(matches!(
            classify(Err(ClientError::Deserialize("bad".into()))),
            Ok(FeedEvent::Resync { .. })
        ));
    }

    #[test]
    fn connection_failures_lose_the_subscription() {
        let io = std::io::Error::new(std::io::ErrorKind::ConnectionReset, "reset");
        assert!(classify(Err(ClientError::Io(io))).is_err());
        assert!(classify(Err(ClientError::Closed)).is_err());
    }
}
