//! The remote change feed: a subscription that survives the server.
//!
//! rhypedb dedicates one connection to each subscription and ends the stream
//! when that connection fails. Ferropress's feed consumers (the regen loop, the
//! hook bridge) must instead see a feed that never ends while the store lives,
//! and must be TOLD when changes may have been missed. So `subscribe` spawns a
//! task that owns the rhypedb subscription and forwards into the returned
//! stream:
//!
//!   * a change becomes [`FeedEvent::Change`] if the consumer's filter admits
//!     it. The wire subscription is unfiltered and the consumer's filter
//!     (`exclude_origin` included) is applied on receipt
//!     ([`crate::feed_filter`]), because the canary below needs its heartbeat
//!     events whatever the consumer subscribed to;
//!   * a heartbeat event (any feed's, from any instance) is never forwarded:
//!     this feed's own beats are reported to its canary, the rest dropped;
//!   * the server's `Lagged` notice (its per-subscription buffer overflowed)
//!     becomes [`FeedEvent::Resync`];
//!   * an undecodable event (the connection's framing is intact, one event was
//!     lost) becomes `Resync`;
//!   * the subscription is LOST when its connection errors or ends, or when the
//!     canary fails. The task then drops the subscription, redials with
//!     exponential backoff, resubscribes, and emits `Resync`: events committed
//!     meanwhile were missed.
//!
//! **Liveness** is proven end to end by the canary ([`crate::canary`]): a
//! heartbeat written over the request pool must arrive on THIS subscription in
//! time. That catches a subscription cut off silently (a middlebox dropping its
//! idle flow, a peer gone without a FIN or RST) even while every other
//! connection to the server works, and its traffic keeps the flow from idling.
//!
//! **Backoff.** The redial delay doubles from
//! [`RemoteOptions::reconnect_initial`] up to [`RemoteOptions::reconnect_max`]
//! and is NOT reset by a successful resubscribe, only by a canary round passing
//! on the new subscription. A server that accepts subscriptions and drops them
//! at once therefore meets a growing delay, not a tight subscribe/`Resync`
//! loop. Subscribing is bounded too (by `connect_timeout + request_timeout`),
//! since the client reads the subscribe acknowledgement without a deadline.
//!
//! The task ends only when the consumer drops the stream or the store is
//! dropped (the store's `alive` channel closes), which ends the stream; it then
//! deletes its heartbeat row.
//!
//! [`RemoteOptions::reconnect_initial`]: crate::RemoteOptions::reconnect_initial
//! [`RemoteOptions::reconnect_max`]: crate::RemoteOptions::reconnect_max

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use futures_core::stream::BoxStream;
use rhypedb_client::{AsyncSubscription, Error as ClientError, Notification, SubscriptionFilter};
use tokio::sync::{mpsc, watch};

use ferropress_core::error::{CoreError, Result};
use ferropress_core::query::{FeedEvent, SubscribeFilter};

use crate::canary::{self, Beats};
use crate::conn::AsyncPool;
use crate::convert::from_notification;
use crate::feed_filter::ConsumerFilter;
use crate::heartbeat::{self, Heartbeat};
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
    let pool = Arc::clone(store.pool());
    let sub = subscribe_once(&pool, &store.opts).await?;
    let (tx, rx) = mpsc::unbounded_channel();
    let task = Feed::new(
        pool,
        ConsumerFilter::from(filter),
        &store.opts,
        store.alive.subscribe(),
        tx,
    );
    tokio::spawn(task.run(sub));
    Ok(Box::pin(Receiver(rx)))
}

/// What the feed reads events from: the rhypedb subscription (or, in this
/// module's tests, a scripted stand-in).
trait EventSource: Send {
    /// The next notification, as `AsyncSubscription::next_event` (cancel-safe).
    fn next_event(
        &mut self,
    ) -> impl Future<Output = std::result::Result<Notification, ClientError>> + Send;
}

impl EventSource for AsyncSubscription {
    fn next_event(
        &mut self,
    ) -> impl Future<Output = std::result::Result<Notification, ClientError>> + Send {
        AsyncSubscription::next_event(self)
    }
}

/// Dial (passing the reconnect check) and subscribe to every change, within
/// `connect_timeout + request_timeout`.
async fn subscribe_once(pool: &AsyncPool, opts: &RemoteOptions) -> Result<AsyncSubscription> {
    let bound = opts.connect_timeout + opts.request_timeout;
    let attempt = async {
        let client = pool.dial().await?;
        client
            .subscribe(SubscriptionFilter::all())
            .await
            .map_err(|e| {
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

struct Feed {
    pool: Arc<AsyncPool>,
    filter: ConsumerFilter,
    opts: RemoteOptions,
    redial: RedialDelay,
    alive: watch::Receiver<()>,
    heartbeat: Heartbeat,
    /// `heartbeat`'s token, readable while the canary borrows `heartbeat`.
    token: String,
    /// The beat the canary awaits, and whether the subscription delivered it.
    beats: Beats,
    /// Set when a canary round passes on the current subscription.
    proven: AtomicBool,
    tx: mpsc::UnboundedSender<FeedEvent>,
}

/// The feed's redial delay (module docs, "Backoff"): doubling from `initial`
/// up to `max`, carried over from one loss to the next, and restarted only
/// after a subscription proved itself.
struct RedialDelay {
    next: Duration,
    initial: Duration,
    max: Duration,
}

impl RedialDelay {
    fn new(opts: &RemoteOptions) -> Self {
        Self {
            next: opts.reconnect_initial,
            initial: opts.reconnect_initial,
            max: opts.reconnect_max,
        }
    }

    /// A subscription was lost; `proven` says whether it had passed a canary
    /// round. Only then does the delay start over.
    fn lost(&mut self, proven: bool) {
        if proven {
            self.next = self.initial;
        }
    }

    /// The delay before the next attempt. The one after it is twice as long
    /// (capped at `max`), whether this attempt succeeds or not.
    fn take(&mut self) -> Duration {
        let delay = self.next;
        self.next = (delay * 2).min(self.max);
        delay
    }
}

/// Why the inner read loop stopped.
enum Stop {
    /// The consumer or the store went away: end the task.
    Shutdown,
    /// The subscription failed or may be cut off: reconnect.
    Lost(String),
}

impl Feed {
    fn new(
        pool: Arc<AsyncPool>,
        filter: ConsumerFilter,
        opts: &RemoteOptions,
        alive: watch::Receiver<()>,
        tx: mpsc::UnboundedSender<FeedEvent>,
    ) -> Self {
        let heartbeat = Heartbeat::new(Arc::clone(&pool), opts.canary_stale_after);
        Self {
            pool,
            filter,
            redial: RedialDelay::new(opts),
            opts: opts.clone(),
            alive,
            token: heartbeat.token().to_owned(),
            heartbeat,
            beats: Beats::new(),
            proven: AtomicBool::new(false),
            tx,
        }
    }

    async fn run(mut self, mut sub: AsyncSubscription) {
        loop {
            let reason = match self.pump(&mut sub).await {
                Stop::Shutdown => break,
                Stop::Lost(reason) => reason,
            };
            tracing::warn!(addr = %self.pool.addr(), %reason, "change feed lost; reconnecting");
            // Drop the old subscription (closing its connection) first.
            drop(sub);
            sub = match self.reconnect().await {
                Some(s) => s,
                None => break,
            };
            let resync = FeedEvent::Resync {
                reason: format!("change feed reconnected after: {reason}"),
            };
            if self.tx.send(resync).is_err() {
                break;
            }
        }
        self.retire().await;
    }

    /// Forward events until the subscription is lost or we are shut down.
    ///
    /// `next_event` is cancel-safe, and is re-created on each turn of the loop;
    /// the canary is one long-lived future that completes only on failure, so
    /// no arm cancels a half-done step and then carries on.
    async fn pump(&mut self, sub: &mut impl EventSource) -> Stop {
        // A new subscription has proven nothing yet, whatever the last did.
        self.proven.store(false, Ordering::SeqCst);
        let canary = canary::run_until_dead(
            &mut self.heartbeat,
            &self.opts,
            &self.beats,
            self.pool.reconnect().watch_generation(),
            &self.proven,
        );
        tokio::pin!(canary);
        loop {
            let next = tokio::select! {
                n = sub.next_event() => n,
                reason = &mut canary => return Stop::Lost(reason),
                _ = self.alive.changed() => return Stop::Shutdown,
                _ = self.tx.closed() => return Stop::Shutdown,
            };
            let event = match classify(next) {
                Ok(Some(event)) => event,
                // A relationship change: not part of the port's feed.
                Ok(None) => continue,
                Err(reason) => {
                    self.pool.reconnect().transport_failed();
                    return Stop::Lost(reason);
                }
            };
            let forward = match event {
                FeedEvent::Change(c) if heartbeat::is_heartbeat(&c) => {
                    if let Some(beat) = heartbeat::own_beat(&c, &self.token) {
                        self.beats.seen(beat);
                    }
                    None
                }
                FeedEvent::Change(c) if !self.filter.admits(&c) => None,
                other => Some(other),
            };
            if let Some(event) = forward
                && self.tx.send(event).is_err()
            {
                return Stop::Shutdown;
            }
        }
    }

    /// Redial and resubscribe, forever, until it works (`Some`) or we are shut
    /// down (`None`). The delay carries over between losses (module docs,
    /// "Backoff"): it restarts from `reconnect_initial` only if the lost
    /// subscription had passed a canary round.
    async fn reconnect(&mut self) -> Option<AsyncSubscription> {
        self.redial.lost(self.proven.load(Ordering::SeqCst));
        loop {
            let delay = self.redial.take();
            tokio::select! {
                _ = tokio::time::sleep(delay) => {}
                _ = self.alive.changed() => return None,
                _ = self.tx.closed() => return None,
            }
            let result = tokio::select! {
                r = subscribe_once(&self.pool, &self.opts) => r,
                _ = self.alive.changed() => return None,
                _ = self.tx.closed() => return None,
            };
            match result {
                Ok(sub) => return Some(sub),
                Err(e) => {
                    tracing::warn!(addr = %self.pool.addr(), error = %e, ?delay, "change feed resubscribe failed");
                }
            }
        }
    }

    /// Delete the feed's heartbeat row on the way out, bounded like one
    /// request. A row left behind (the server unreachable now) is swept later
    /// by another feed's canary.
    async fn retire(&mut self) {
        let bound = self.opts.request_timeout;
        match tokio::time::timeout(bound, self.heartbeat.retire()).await {
            Ok(Ok(())) => {}
            Ok(Err(e)) => {
                tracing::warn!(error = %e, "change feed: deleting its heartbeat row failed")
            }
            Err(_) => tracing::warn!(?bound, "change feed: deleting its heartbeat row timed out"),
        }
    }
}

/// What one read from the subscription means for the feed: an event to forward,
/// nothing (`Ok(None)`: an edge event, which the port's feed does not carry, see
/// `RhypeStore::subscribe`), or (`Err`) the subscription is lost and must be
/// redialled, with the reason.
fn classify(
    next: std::result::Result<Notification, ClientError>,
) -> std::result::Result<Option<FeedEvent>, String> {
    match next {
        Ok(Notification::Change(c)) if c.edge.is_some() => Ok(None),
        Ok(Notification::Change(c)) => Ok(Some(FeedEvent::Change(from_notification(c)))),
        Ok(Notification::Lagged) => Ok(Some(FeedEvent::Resync {
            reason: "the server dropped events for this lagging subscriber".to_owned(),
        })),
        // A malformed event payload: the framing is intact and the
        // subscription live, but that one change is lost.
        Err(ClientError::Deserialize(e)) => Ok(Some(FeedEvent::Resync {
            reason: format!("an undecodable change event was dropped: {e}"),
        })),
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
            Ok(Some(FeedEvent::Resync { .. }))
        ));
    }

    #[test]
    fn an_undecodable_event_becomes_resync_without_reconnecting() {
        assert!(matches!(
            classify(Err(ClientError::Deserialize("bad".into()))),
            Ok(Some(FeedEvent::Resync { .. }))
        ));
    }

    fn redial_delay() -> RedialDelay {
        RedialDelay::new(&RemoteOptions {
            reconnect_initial: Duration::from_millis(100),
            reconnect_max: Duration::from_millis(800),
            ..RemoteOptions::default()
        })
    }

    /// A subscription lost again right after each successful resubscribe
    /// (never proven by a canary round) keeps backing off, up to the cap,
    /// rather than resubscribing and resyncing every `reconnect_initial`.
    #[test]
    fn rapid_repeated_losses_keep_backing_off() {
        let mut delay = redial_delay();
        let mut seen = Vec::new();
        for _ in 0..5 {
            delay.lost(false);
            // The resubscribe succeeds at once, and is lost again.
            seen.push(delay.take().as_millis());
        }
        assert_eq!(seen, [100, 200, 400, 800, 800]);
    }

    /// Failed resubscribe attempts within one outage back off too.
    #[test]
    fn failed_attempts_back_off() {
        let mut delay = redial_delay();
        delay.lost(false);
        let seen: Vec<_> = (0..3).map(|_| delay.take().as_millis()).collect();
        assert_eq!(seen, [100, 200, 400]);
    }

    /// Once a subscription has passed a canary round, its loss starts over
    /// from the initial delay.
    #[test]
    fn a_proven_subscription_restarts_the_backoff() {
        let mut delay = redial_delay();
        delay.lost(false);
        delay.take();
        delay.lost(false);
        assert_eq!(delay.take().as_millis(), 200);
        delay.lost(true);
        assert_eq!(delay.take().as_millis(), 100);
    }

    /// A subscription that ends at once, as one dropped right after its
    /// subscribe would.
    struct EndsAtOnce;

    impl EventSource for EndsAtOnce {
        fn next_event(
            &mut self,
        ) -> impl Future<Output = std::result::Result<Notification, ClientError>> + Send {
            std::future::ready(Err(ClientError::Closed))
        }
    }

    /// A feed over a pool whose one connection goes to a listener that never
    /// answers: `pump` gets that far without a server, and its canary's first
    /// round is a whole (default) interval away.
    async fn feed() -> (Feed, mpsc::UnboundedReceiver<FeedEvent>, watch::Sender<()>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let addr = listener.local_addr().expect("local addr").to_string();
        let opts = RemoteOptions::default();
        let first = rhypedb_client::AsyncClient::connect_with(
            addr.as_str(),
            &crate::conn::client_config(&opts),
        )
        .await
        .expect("connect");
        let reconnect = Arc::new(crate::reconnect::Reconnect::new(
            "http://127.0.0.1:1".to_owned(),
            opts.clone(),
        ));
        let pool = Arc::new(AsyncPool::new(addr, &opts, first, reconnect));
        let (alive, alive_rx) = watch::channel(());
        let (tx, rx) = mpsc::unbounded_channel();
        let filter = ConsumerFilter::from(SubscribeFilter::default());
        (Feed::new(pool, filter, &opts, alive_rx, tx), rx, alive)
    }

    /// Each new subscription starts unproven: one lost before its first
    /// canary round passed must not restart the redial backoff because the
    /// subscription before it had passed one.
    #[tokio::test]
    async fn each_subscription_starts_unproven() {
        let (mut feed, _events, _alive) = feed().await;
        // The previous subscription passed a canary round.
        feed.proven.store(true, Ordering::SeqCst);
        assert!(matches!(feed.pump(&mut EndsAtOnce).await, Stop::Lost(_)));
        assert!(
            !feed.proven.load(Ordering::SeqCst),
            "the new subscription inherited the last one's proof"
        );
    }

    #[test]
    fn connection_failures_lose_the_subscription() {
        let io = std::io::Error::new(std::io::ErrorKind::ConnectionReset, "reset");
        assert!(classify(Err(ClientError::Io(io))).is_err());
        assert!(classify(Err(ClientError::Closed)).is_err());
    }
}
