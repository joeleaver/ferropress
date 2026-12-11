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
//! **Only this feed's own beats count.** The canary says which beat it awaits
//! before writing it ([`Beats`]), and a round passes only when the event
//! carrying exactly that beat arrives. The number in an event is read from the
//! row, which anything with write access to the server can set: a beat the
//! canary did not just write, however high, proves nothing and is ignored.
//!
//! **A failed heartbeat write proves nothing either way**, so the next round
//! tries again; it never resyncs by itself. Nothing is lost meanwhile: a
//! subscription cut off during the outage fails the first round whose write
//! succeeds, and that is when the `Resync` comes. But while writes fail, the
//! feed's liveness goes unchecked, so the failures escalate: fewer than
//! [`ESCALATE_AFTER`] in a row are warnings, and from then on each is an error
//! carrying `liveness = "unchecked"` and the count, for log alerting to match.
//! The round whose write succeeds again logs that checking resumed. That
//! `liveness` is the change feed's, and only a log field: it feeds neither of
//! the server's health probes. A store outage shows there only once a rebuild
//! it makes fail stalls the regen loop, which fails readiness (`/readyz`) and
//! never liveness (`/healthz`): a restart would not bring the store back.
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

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use tokio::sync::watch;

use crate::RemoteOptions;
use crate::heartbeat::Heartbeat;

/// Heartbeat writes failed in a row from which each further failure is an
/// error (module docs).
pub(crate) const ESCALATE_AFTER: u32 = 3;

/// The beat a canary round awaits, and whether the subscription delivered it.
/// The canary names the beat before writing it ([`Self::expect`]); the feed's
/// read loop reports each beat its own row's events carry ([`Self::seen`]),
/// and only the awaited one counts.
pub(crate) struct Beats {
    /// The beat the current round awaits (0: none yet; beats start at 1).
    awaited: AtomicU64,
    /// The last awaited beat the subscription delivered.
    delivered: watch::Sender<u64>,
}

impl Beats {
    pub(crate) fn new() -> Self {
        Self {
            awaited: AtomicU64::new(0),
            delivered: watch::channel(0).0,
        }
    }

    /// The round about to write `beat` awaits it, and no other.
    fn expect(&self, beat: u64) {
        self.awaited.store(beat, Ordering::SeqCst);
    }

    /// The subscription delivered an event of this feed's row carrying `beat`.
    pub(crate) fn seen(&self, beat: u64) {
        if beat != 0 && beat == self.awaited.load(Ordering::SeqCst) {
            self.delivered.send_replace(beat);
        }
    }

    /// Resolves once the awaited `beat` was delivered (at once if it already
    /// was).
    async fn arrival(&self, beat: u64) {
        let mut delivered = self.delivered.subscribe();
        // `self` holds the sender, so the channel cannot close while this
        // waits.
        let _ = delivered.wait_for(|seen| *seen == beat).await;
    }
}

/// How bad a failed heartbeat write is, given the ones before it.
#[derive(Debug, PartialEq, Eq)]
enum Severity {
    /// Fewer than [`ESCALATE_AFTER`] in a row: a round or two went unchecked.
    Warn,
    /// [`ESCALATE_AFTER`] or more in a row: liveness is going unchecked.
    Error,
}

/// The heartbeat writes that failed in a row (module docs).
#[derive(Debug, Default)]
struct WriteFailures {
    in_a_row: u32,
}

impl WriteFailures {
    /// One more write failed.
    fn failed(&mut self) -> Severity {
        self.in_a_row = self.in_a_row.saturating_add(1);
        if self.in_a_row >= ESCALATE_AFTER {
            Severity::Error
        } else {
            Severity::Warn
        }
    }

    /// A write succeeded. Returns how many had failed in a row before it, if
    /// they had escalated.
    fn succeeded(&mut self) -> Option<u32> {
        let escalated = (self.in_a_row >= ESCALATE_AFTER).then_some(self.in_a_row);
        self.in_a_row = 0;
        escalated
    }
}

/// Run canary rounds (module docs) until one fails, and return why.
///
/// `beats` is shared with the feed's read loop, which reports the beats the
/// subscription delivers. `redials` is the request side's redial generation.
/// `proven` is set after each passed round.
///
/// Cancel-safe as the feed uses it: the feed drops this future only when it
/// drops the subscription too, and an unfinished heartbeat write is simply
/// abandoned (the next feed's first round writes a later beat).
pub(crate) async fn run_until_dead(
    heartbeat: &mut Heartbeat,
    opts: &RemoteOptions,
    beats: &Beats,
    mut redials: watch::Receiver<u64>,
    proven: &AtomicBool,
) -> String {
    let mut failures = WriteFailures::default();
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
        let beat = heartbeat.next_beat();
        beats.expect(beat);
        if let Err(e) = heartbeat.write(beat).await {
            match failures.failed() {
                Severity::Warn => tracing::warn!(
                    error = %e,
                    "change feed canary: heartbeat write failed; trying again next round"
                ),
                Severity::Error => tracing::error!(
                    error = %e,
                    consecutive_failures = failures.in_a_row,
                    liveness = "unchecked",
                    "change feed canary: heartbeat writes keep failing, so whether the \
                     change feed still delivers goes unchecked until one succeeds"
                ),
            }
            continue;
        }
        if let Some(failed) = failures.succeeded() {
            tracing::info!(
                consecutive_failures = failed,
                liveness = "checked",
                "change feed canary: heartbeat writes work again; liveness checks resumed"
            );
        }
        if tokio::time::timeout(opts.canary_timeout, beats.arrival(beat))
            .await
            .is_err()
        {
            return format!(
                "the canary's heartbeat {beat} was written but did not arrive on the \
                 subscription within {:?}",
                opts.canary_timeout
            );
        }
        proven.store(true, Ordering::SeqCst);
        match heartbeat.sweep_stale().await {
            Ok(0) => {}
            Ok(n) => tracing::info!(rows = n, "change feed canary: deleted stale heartbeat rows"),
            Err(e) => {
                tracing::warn!(error = %e, "change feed canary: sweeping stale heartbeat rows failed")
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    /// Whether `beat` arrives within a moment.
    async fn arrives(beats: &Beats, beat: u64) -> bool {
        tokio::time::timeout(Duration::from_millis(50), beats.arrival(beat))
            .await
            .is_ok()
    }

    /// A beat the canary did not just write (a forged huge one, or another of
    /// its own) never passes a round; the awaited one does.
    #[tokio::test]
    async fn only_the_awaited_beat_passes_a_round() {
        let beats = Beats::new();
        beats.expect(5);
        beats.seen(u64::MAX);
        beats.seen(4);
        beats.seen(6);
        assert!(!arrives(&beats, 5).await, "a beat other than 5 passed");
        beats.seen(5);
        assert!(arrives(&beats, 5).await);
    }

    /// A forged beat seen after one round passed does not pass the next.
    #[tokio::test]
    async fn a_forged_beat_never_carries_over_to_later_rounds() {
        let beats = Beats::new();
        beats.expect(1);
        beats.seen(1);
        assert!(arrives(&beats, 1).await);
        beats.seen(u64::MAX);
        beats.expect(2);
        assert!(!arrives(&beats, 2).await, "beat 2 passed unseen");
        beats.seen(2);
        assert!(arrives(&beats, 2).await);
    }

    /// Before the first round awaits anything, no beat counts.
    #[tokio::test]
    async fn nothing_awaited_passes_nothing() {
        let beats = Beats::new();
        beats.seen(0);
        beats.seen(1);
        assert!(!arrives(&beats, 1).await);
    }

    /// Failures warn until [`ESCALATE_AFTER`] in a row, then each is an error
    /// until a write succeeds, which reports the run it ended; the count then
    /// starts over.
    #[test]
    fn write_failures_escalate_and_recover() {
        let mut failures = WriteFailures::default();
        for _ in 1..ESCALATE_AFTER {
            assert_eq!(failures.failed(), Severity::Warn);
        }
        assert_eq!(failures.failed(), Severity::Error);
        assert_eq!(failures.failed(), Severity::Error);
        assert_eq!(failures.succeeded(), Some(ESCALATE_AFTER + 1));
        assert_eq!(failures.failed(), Severity::Warn);
        // A run that never escalated reports nothing when it ends.
        assert_eq!(failures.succeeded(), None);
    }
}
