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
//!   * the subscription is LOST when its connection errors or ends, when the
//!     liveness probe fails, or when the request side redialled after a
//!     transport failure (see [`crate::reconnect`]). The task then drops the
//!     subscription, redials with exponential backoff (bounded per step by
//!     [`RemoteOptions::reconnect_max`]), resubscribes, and emits `Resync`:
//!     events committed meanwhile were missed.
//!
//! **Liveness.** A subscription is silent while nothing matches its filter, and
//! at the pinned rhypedb rev it has no keepalive or heartbeat (rhypedb#71), so
//! a half-open connection (the server or a middlebox gone without a FIN or
//! RST) would otherwise leave the feed waiting forever. Alongside the
//! subscription the task keeps a probe connection to the same server and pings
//! it every [`RemoteOptions::liveness_interval`]; a ping that fails or takes
//! longer than [`RemoteOptions::liveness_timeout`] loses the subscription. The
//! probe checks the server and the path to it, not the subscription's own
//! socket (which the client does not expose). A subscription cut off while
//! fresh connections to its server still work is caught only when a request on
//! the pool meets a connection cut off the same way (the redial signal above);
//! closing that last gap needs a protocol keepalive. Subscribing is bounded
//! too (by `connect_timeout + request_timeout`), since the client reads the
//! subscribe acknowledgement without a deadline.
//!
//! The task ends only when the consumer drops the stream or the store is
//! dropped (the store's `alive` channel closes), which ends the stream.
//!
//! [`RemoteOptions::reconnect_max`]: crate::RemoteOptions::reconnect_max
//! [`RemoteOptions::liveness_interval`]: crate::RemoteOptions::liveness_interval
//! [`RemoteOptions::liveness_timeout`]: crate::RemoteOptions::liveness_timeout

use std::sync::Arc;
use std::time::Duration;

use futures_core::stream::BoxStream;
use rhypedb_client::{AsyncSubscription, Error as ClientError, Notification, SubscriptionFilter};
use tokio::sync::{mpsc, watch};

use ferropress_core::error::{CoreError, Result};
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
    let mut redials = pool.reconnect().watch_generation();
    let sub = subscribe_once(&pool, &filter, &store.opts, &mut redials).await?;
    let (tx, rx) = mpsc::unbounded_channel();
    let task = Feed {
        pool,
        filter,
        opts: store.opts.clone(),
        alive: store.alive.subscribe(),
        redials,
        tx,
    };
    tokio::spawn(task.run(sub));
    Ok(Box::pin(Receiver(rx)))
}

/// Dial (passing the reconnect check), mark the current redial generation as
/// seen, and subscribe, all within `connect_timeout + request_timeout`.
async fn subscribe_once(
    pool: &AsyncPool,
    filter: &SubscriptionFilter,
    opts: &RemoteOptions,
    redials: &mut watch::Receiver<u64>,
) -> Result<AsyncSubscription> {
    let bound = opts.connect_timeout + opts.request_timeout;
    let attempt = async {
        let client = pool.dial().await?;
        // Redials before this point are covered by the subscription being
        // made now; only later ones mean it may have been cut off.
        redials.mark_unchanged();
        client.subscribe(filter.clone()).await.map_err(|e| {
            pool.reconnect().transport_failed();
            crate::error::Failure::from_client(e).into_core(pool.addr())
        })
    };
    match tokio::time::timeout(bound, attempt).await {
        Ok(result) => result,
        Err(_) => {
            pool.reconnect().transport_failed();
            Err(CoreError::Unavailable(format!(
                "rhypedb at {}: subscribing took longer than {bound:?}",
                pool.addr()
            )))
        }
    }
}

/// Ping the server on a dedicated probe connection every `interval`, each
/// ping bounded by `timeout`. Returns only when a check fails, with why.
async fn probe_until_dead(pool: Arc<AsyncPool>, opts: RemoteOptions) -> String {
    let bound = opts.connect_timeout + opts.request_timeout;
    let probe = match tokio::time::timeout(bound, pool.dial()).await {
        Ok(Ok(client)) => client,
        Ok(Err(e)) => return format!("the liveness probe could not connect: {e}"),
        Err(_) => return format!("the liveness probe could not connect within {bound:?}"),
    };
    loop {
        tokio::time::sleep(opts.liveness_interval).await;
        match tokio::time::timeout(opts.liveness_timeout, probe.ping()).await {
            Ok(Ok(())) => {}
            Ok(Err(e)) => {
                pool.reconnect().transport_failed();
                return format!("the liveness ping failed: {e}");
            }
            Err(_) => {
                pool.reconnect().transport_failed();
                return format!(
                    "the server did not answer a liveness ping within {:?}",
                    opts.liveness_timeout
                );
            }
        }
    }
}

struct Feed {
    pool: Arc<AsyncPool>,
    filter: SubscriptionFilter,
    opts: RemoteOptions,
    alive: watch::Receiver<()>,
    /// The request side's redial generation ([`crate::reconnect`]).
    redials: watch::Receiver<u64>,
    tx: mpsc::UnboundedSender<FeedEvent>,
}

/// Why the inner read loop stopped.
enum Stop {
    /// The consumer or the store went away: end the task.
    Shutdown,
    /// The subscription failed or may be cut off: reconnect.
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
            // Drop the old subscription (closing its connection) first.
            drop(sub);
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

    /// Forward events until the subscription is lost or we are shut down.
    ///
    /// `next_event` is re-created on each turn of the loop but only dropped
    /// unfinished when the loop ends: the liveness probe is one long-lived
    /// future that completes only on failure, so no arm cancels a half-read
    /// event and then reads on.
    async fn pump(&mut self, sub: &mut AsyncSubscription) -> Stop {
        let probe = probe_until_dead(Arc::clone(&self.pool), self.opts.clone());
        tokio::pin!(probe);
        loop {
            let next = tokio::select! {
                n = sub.next_event() => n,
                reason = &mut probe => return Stop::Lost(reason),
                changed = self.redials.changed() => return match changed {
                    Ok(()) => Stop::Lost(
                        "the request side redialled the server after a transport failure"
                            .to_owned(),
                    ),
                    // The store (which owns the sender) is gone.
                    Err(_) => Stop::Shutdown,
                },
                _ = self.alive.changed() => return Stop::Shutdown,
                _ = self.tx.closed() => return Stop::Shutdown,
            };
            let event = match classify(next) {
                Ok(event) => event,
                Err(reason) => {
                    self.pool.reconnect().transport_failed();
                    return Stop::Lost(reason);
                }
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
            let attempt = subscribe_once(&self.pool, &self.filter, &self.opts, &mut self.redials);
            let result = tokio::select! {
                r = attempt => r,
                _ = self.alive.changed() => return None,
                _ = self.tx.closed() => return None,
            };
            match result {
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
