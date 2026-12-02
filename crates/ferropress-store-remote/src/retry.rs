//! The request retry policy, shared by the async pool and the sync connection.
//!
//! The server may restart under a running app (jkbase restarts its managed DB
//! in place), so a request that meets a dead or unreachable server keeps
//! redialling with capped exponential backoff for up to
//! [`RemoteOptions::reconnect_deadline`] before failing `Unavailable`. What may
//! be re-sent is decided by what the failure proves:
//!
//!   * the request certainly never reached the server (connect failure, a
//!     connection already latched dead): re-sent, read or write;
//!   * the connection dropped mid-flight (`sent`): only a read
//!     ([`Idempotency::Read`]) is re-sent. A write may have committed, so it
//!     fails at once saying its outcome is unknown, never blindly re-sent;
//!   * an engine write conflict: the write did not commit, so it is re-run with
//!     a short linear backoff, bounded exactly like the embedded adapter's
//!     `retry_write` (8 attempts).
//!
//! [`RemoteOptions::reconnect_deadline`]: crate::RemoteOptions::reconnect_deadline

use std::time::{Duration, Instant};

use crate::RemoteOptions;
use crate::error::Failure;

/// Whether a request may be repeated after its connection dropped mid-flight.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Idempotency {
    /// A read: repeating it is harmless.
    Read,
    /// A write: repeating it after an unknown outcome could apply it twice.
    Write,
}

/// Write-conflict retry bound, matching the embedded adapter's `retry_write`.
const MAX_CONFLICT_ATTEMPTS: u32 = 8;

fn conflict_backoff(attempt: u32) -> Duration {
    Duration::from_millis(2 * u64::from(attempt))
}

/// What the retry loop does after a failed attempt.
#[derive(Debug)]
pub(crate) enum Next {
    Retry { backoff: Option<Duration> },
    Fail(Failure),
}

/// The transport backoff bounds, taken from [`RemoteOptions`].
#[derive(Debug, Clone, Copy)]
pub(crate) struct Backoff {
    initial: Duration,
    max: Duration,
    deadline: Duration,
}

impl Backoff {
    pub(crate) fn from_options(opts: &RemoteOptions) -> Self {
        Self {
            initial: opts.reconnect_initial,
            max: opts.reconnect_max,
            deadline: opts.reconnect_deadline,
        }
    }
}

/// One request's retry state.
pub(crate) struct Attempts {
    backoff: Backoff,
    /// Transport retries so far.
    transport: u32,
    conflicts: u32,
    /// When the first transport failure happened: the deadline runs from here.
    outage_since: Option<Instant>,
}

impl Attempts {
    pub(crate) fn new(backoff: Backoff) -> Self {
        Self {
            backoff,
            transport: 0,
            conflicts: 0,
            outage_since: None,
        }
    }

    /// Decide on `failure`, which happened at `now`.
    pub(crate) fn after(&mut self, failure: Failure, idem: Idempotency, now: Instant) -> Next {
        match failure {
            Failure::WriteConflict if self.conflicts + 1 < MAX_CONFLICT_ATTEMPTS => {
                self.conflicts += 1;
                Next::Retry {
                    backoff: Some(conflict_backoff(self.conflicts)),
                }
            }
            Failure::Transport { sent, .. } if !sent || idem == Idempotency::Read => {
                let since = *self.outage_since.get_or_insert(now);
                if now.duration_since(since) >= self.backoff.deadline {
                    return Next::Fail(failure);
                }
                self.transport += 1;
                Next::Retry {
                    backoff: self.transport_delay(),
                }
            }
            other => Next::Fail(other),
        }
    }

    /// The first transport retry redials at once (the usual case is one stale
    /// connection); later ones back off, doubling from `initial` up to `max`.
    fn transport_delay(&self) -> Option<Duration> {
        if self.transport <= 1 {
            return None;
        }
        let doublings = (self.transport - 2).min(16);
        Some(
            self.backoff
                .initial
                .saturating_mul(1 << doublings)
                .min(self.backoff.max),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn transport(sent: bool) -> Failure {
        Failure::Transport {
            message: "x".into(),
            sent,
        }
    }

    fn policy() -> Backoff {
        Backoff {
            initial: Duration::from_millis(100),
            max: Duration::from_millis(400),
            deadline: Duration::from_secs(10),
        }
    }

    #[test]
    fn writes_are_never_repeated_after_a_mid_flight_drop() {
        let mut a = Attempts::new(policy());
        assert!(matches!(
            a.after(transport(true), Idempotency::Write, Instant::now()),
            Next::Fail(Failure::Transport { sent: true, .. })
        ));
    }

    #[test]
    fn unsent_requests_and_reads_redial_with_capped_backoff() {
        for (sent, idem) in [(false, Idempotency::Write), (true, Idempotency::Read)] {
            let mut a = Attempts::new(policy());
            let t0 = Instant::now();
            let delays: Vec<Option<Duration>> = (0..5)
                .map(|_| match a.after(transport(sent), idem, t0) {
                    Next::Retry { backoff } => backoff,
                    Next::Fail(f) => panic!("gave up early: {f:?}"),
                })
                .collect();
            let ms = |n| Some(Duration::from_millis(n));
            assert_eq!(delays, vec![None, ms(100), ms(200), ms(400), ms(400)]);
        }
    }

    #[test]
    fn transport_retries_stop_at_the_deadline() {
        let mut a = Attempts::new(policy());
        let t0 = Instant::now();
        assert!(matches!(
            a.after(transport(false), Idempotency::Read, t0),
            Next::Retry { .. }
        ));
        assert!(matches!(
            a.after(
                transport(false),
                Idempotency::Read,
                t0 + Duration::from_secs(9)
            ),
            Next::Retry { .. }
        ));
        assert!(matches!(
            a.after(
                transport(false),
                Idempotency::Read,
                t0 + Duration::from_secs(10)
            ),
            Next::Fail(_)
        ));
    }

    #[test]
    fn write_conflicts_retry_with_the_embedded_bound() {
        let mut a = Attempts::new(policy());
        for _ in 1..MAX_CONFLICT_ATTEMPTS {
            assert!(matches!(
                a.after(Failure::WriteConflict, Idempotency::Write, Instant::now()),
                Next::Retry { backoff: Some(_) }
            ));
        }
        assert!(matches!(
            a.after(Failure::WriteConflict, Idempotency::Write, Instant::now()),
            Next::Fail(Failure::WriteConflict)
        ));
    }
}
