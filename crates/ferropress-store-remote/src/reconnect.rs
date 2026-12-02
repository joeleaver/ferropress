//! What a redial after a transport failure must do, shared by the async pool,
//! the sync connection and the change feed.
//!
//! A transport failure (a request's connection dropping or timing out, a stale
//! connection failing its pre-write ping, a dial failing, a feed's
//! subscription failing) means the server may have gone away: restarted,
//! failed over, or cut off behind a half-open connection. Two things follow
//! once a connection is dialled again:
//!
//!   * **the schema is checked again** before the new connection is used. The
//!     server that answers now may have been started with another schema, and
//!     writing into it would corrupt data the same way connecting to it at
//!     startup would;
//!   * **[`Reconnect::generation`] is bumped.** The pool retires idle
//!     connections from before it, and every change feed runs a canary round
//!     at once ([`crate::canary`]): whatever cut the request side off may have
//!     cut a subscription off too. A redial is NOT by itself a reason to
//!     resync. A pooled connection reaped while idle by a middlebox, or a
//!     request that outran `request_timeout`, says nothing about the
//!     subscription's own connection; the canary round finds out, and the feed
//!     emits `Resync` only if its subscription no longer delivers (or failed
//!     outright).
//!
//! Failures are counted, and the count already verified is recorded, rather
//! than kept as a flag: a failure that happens while a re-verification is in
//! flight is then still owed its own re-verification.

use std::sync::Arc;
use std::sync::Mutex as StdMutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use ferropress_core::error::{CoreError, Result};
use tokio::sync::watch;

use crate::RemoteOptions;
use crate::schema_check;

/// Transport-failure bookkeeping for one store (see the module docs).
pub(crate) struct Reconnect {
    http_base: String,
    opts: RemoteOptions,
    /// Transport failures seen so far.
    failures: AtomicU64,
    /// The value of `failures` the last successful re-verification covered.
    verified: AtomicU64,
    /// Serializes re-verification, so concurrent redials check the schema once.
    gate: StdMutex<()>,
    /// Bumped after each successful re-verification; the feed watches it.
    generation: watch::Sender<u64>,
}

impl Reconnect {
    pub(crate) fn new(http_base: String, opts: RemoteOptions) -> Self {
        Self {
            http_base,
            opts,
            failures: AtomicU64::new(0),
            verified: AtomicU64::new(0),
            gate: StdMutex::new(()),
            generation: watch::channel(0).0,
        }
    }

    /// Record a transport failure: the next successful dial re-verifies.
    pub(crate) fn transport_failed(&self) {
        self.failures.fetch_add(1, Ordering::SeqCst);
    }

    /// Whether a dial now would owe a re-verification.
    fn owed(&self) -> bool {
        self.failures.load(Ordering::SeqCst) != self.verified.load(Ordering::SeqCst)
    }

    /// Call after a successful dial, before the connection is used. When a
    /// transport failure has happened since the last check, verify the schema
    /// again (blocking: an HTTP GET, retried for up to
    /// [`RemoteOptions::reconnect_deadline`]) and then bump the generation. A
    /// failed check fails the caller's request and stays owed, so the next dial
    /// checks again.
    pub(crate) fn after_dial(&self) -> Result<()> {
        if !self.owed() {
            return Ok(());
        }
        // A poisoned gate guards nothing but the ordering of checks.
        let _gate = self.gate.lock().unwrap_or_else(|p| p.into_inner());
        let failures = self.failures.load(Ordering::SeqCst);
        if failures == self.verified.load(Ordering::SeqCst) {
            // Another redial checked while this one waited for the gate.
            return Ok(());
        }
        let deadline = Instant::now() + self.opts.reconnect_deadline;
        schema_check::verify(&self.http_base, &self.opts, deadline)?;
        self.verified.store(failures, Ordering::SeqCst);
        self.generation.send_modify(|g| *g += 1);
        tracing::info!(
            http = %self.http_base,
            "rhypedb redialled after a transport failure; schema verified again"
        );
        Ok(())
    }

    /// [`after_dial`](Self::after_dial) for async callers: the check (when one
    /// is owed) runs on the blocking pool.
    pub(crate) async fn after_dial_async(self: &Arc<Self>) -> Result<()> {
        if !self.owed() {
            return Ok(());
        }
        let this = Arc::clone(self);
        tokio::task::spawn_blocking(move || this.after_dial())
            .await
            .map_err(|e| CoreError::Store(format!("the schema re-check task failed: {e}")))?
    }

    /// The current redial generation. A connection dialled in an earlier one
    /// predates the last recovery from a transport failure.
    pub(crate) fn generation(&self) -> u64 {
        *self.generation.borrow()
    }

    /// A receiver of the redial generation, for the change feed.
    pub(crate) fn watch_generation(&self) -> watch::Receiver<u64> {
        self.generation.subscribe()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// No failure, no check: the HTTP address is never contacted (it is not
    /// even a URL here, so a check would fail).
    #[test]
    fn a_dial_with_no_failure_since_the_last_check_owes_nothing() {
        let rc = Reconnect::new("not a url".into(), RemoteOptions::default());
        let generation = rc.watch_generation();
        assert!(rc.after_dial().is_ok());
        assert!(!generation.has_changed().expect("sender alive"));
    }

    /// After a failure the check is owed, and a failed check stays owed (and
    /// bumps nothing) rather than letting the connection be used unchecked.
    #[test]
    fn a_failed_recheck_stays_owed() {
        let rc = Reconnect::new("not a url".into(), RemoteOptions::default());
        let generation = rc.watch_generation();
        rc.transport_failed();
        assert!(matches!(rc.after_dial(), Err(CoreError::Validation(_))));
        assert!(rc.owed());
        assert!(matches!(rc.after_dial(), Err(CoreError::Validation(_))));
        assert!(!generation.has_changed().expect("sender alive"));
    }
}
