//! The change feed's end-to-end canary: proof that THE subscription delivers.
//!
//! A subscription whose flow a NAT or load balancer dropped for being idle
//! (an AWS NLB after 350s, Cloud NAT), or whose peer vanished, just goes
//! quiet: no error, no EOF. Checking the server on another connection cannot
//! see that, since the other connection's flow is fine. rhypedb-client now
//! offers TCP keepalive and a protocol heartbeat on subscriptions
//! (rhypedb#71), but both show only that the connection is up, not that this
//! subscription still delivers committed writes, so the adapter asks for
//! neither (`conn::client_config`) and keeps the one check that proves it.
//!
//! So every [`RemoteOptions::canary_interval`] the canary rewrites the feed's
//! heartbeat row ([`crate::heartbeat`]) over the request pool and requires the
//! write's change event to arrive on the feed's own subscription within
//! [`RemoteOptions::canary_timeout`]. A beat that arrives proves the
//! subscription delivered everything committed before it (a subscription
//! delivers in commit order and reports any drop as `Lagged`). A beat that does
//! not arrive means the subscription is cut off: the canary returns, and the
//! feed resubscribes and emits `Resync`. The heartbeat event is also traffic on
//! the subscription flow, so a middlebox never sees it idle for longer than one
//! interval.
//!
//! **A failed heartbeat write proves nothing either way**, so it is logged and
//! the next round tries again; it never resyncs by itself. Nothing is lost
//! meanwhile: a subscription cut off during the outage fails the first round
//! whose write succeeds, and that is when the `Resync` comes.
//!
//! **Redials.** When the request side redials after a transport failure (see
//! [`crate::reconnect`]), the canary runs a round at once instead of waiting
//! for the timer: whatever cut a pooled connection off may have cut the
//! subscription off too, and this finds out within `canary_timeout`. A redial
//! is not itself a reason to resync: when the round passes, the subscription
//! demonstrably still delivers.
//!
//! [`RemoteOptions::canary_interval`]: crate::RemoteOptions::canary_interval
//! [`RemoteOptions::canary_timeout`]: crate::RemoteOptions::canary_timeout

use std::sync::atomic::{AtomicBool, Ordering};

use tokio::sync::watch;

use crate::RemoteOptions;
use crate::heartbeat::Heartbeat;

/// Run canary rounds (module docs) until one fails, and return why.
///
/// `delivered` carries the highest own beat the subscription has delivered
/// (the feed's read loop publishes it). `redials` is the request side's redial
/// generation. `proven` is set after each passed round.
///
/// Cancel-safe as the feed uses it: the feed drops this future only when it
/// drops the subscription too, and an unfinished heartbeat write is simply
/// abandoned (the next feed's first round writes a later beat).
pub(crate) async fn run_until_dead(
    heartbeat: &mut Heartbeat,
    opts: &RemoteOptions,
    mut delivered: watch::Receiver<u64>,
    mut redials: watch::Receiver<u64>,
    proven: &AtomicBool,
) -> String {
    loop {
        tokio::select! {
            _ = tokio::time::sleep(opts.canary_interval) => {}
            changed = redials.changed() => {
                if changed.is_err() {
                    // The store's reconnect bookkeeping outlives every feed.
                    return "the store's reconnect bookkeeping went away".to_owned();
                }
            }
        }
        let beat = match heartbeat.write().await {
            Ok(beat) => beat,
            Err(e) => {
                tracing::warn!(error = %e, "change feed canary: heartbeat write failed; trying again next round");
                continue;
            }
        };
        // Only whether it arrived is kept: the borrowed value must not live
        // across the awaits below.
        let arrived = tokio::time::timeout(opts.canary_timeout, async {
            delivered.wait_for(|seen| *seen >= beat).await.is_ok()
        })
        .await;
        match arrived {
            Ok(true) => {}
            Ok(false) => return "the feed stopped reading its subscription".to_owned(),
            Err(_) => {
                return format!(
                    "the canary's heartbeat {beat} was written but did not arrive on the \
                     subscription within {:?}",
                    opts.canary_timeout
                );
            }
        }
        proven.store(true, Ordering::SeqCst);
        match heartbeat.sweep_stale(opts.canary_stale_after).await {
            Ok(0) => {}
            Ok(n) => tracing::info!(rows = n, "change feed canary: deleted stale heartbeat rows"),
            Err(e) => {
                tracing::warn!(error = %e, "change feed canary: sweeping stale heartbeat rows failed")
            }
        }
    }
}
