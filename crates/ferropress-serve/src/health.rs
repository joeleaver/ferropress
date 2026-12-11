//! The regen loop's health, as the server's health probes report it.
//!
//! The site serves correct pages only while the regen loop keeps its derived state (the
//! live handles and the prerender cache) current. Two things stop that, and both are
//! reported through [`PrerenderCache::health`](crate::PrerenderCache::health):
//!
//!   * **The loop ended** ([`RegenHealth::Ended`]): its feed closed, or its task failed or
//!     panicked. Nothing will apply the next change again, so the cache is neither filled
//!     nor read from then on (see [`PrerenderCache`](crate::PrerenderCache), "A dead regen
//!     loop stops the fills and the reads"). Only a restart recovers.
//!   * **A rebuild keeps failing** ([`RegenHealth::Stalled`]): a step the loop must not
//!     skip (a gap rebuild, or a table reload on its own feed) is retried until it
//!     succeeds, because no later event is owed for what it would pick up. Once one has
//!     failed [`ESCALATE_AFTER`] times in a row it is logged as an error that names the
//!     escalation, and the loop reports itself stalled until that step succeeds. Changes
//!     wait in the feed meanwhile.
//!
//! The two states call for different actions, so the server reports them through two
//! probes (`ferropress-http`'s `health` module): readiness (`/readyz`) fails in both, since
//! either way the instance's live state may lag the store; liveness (`/healthz`) fails only
//! once the loop has ended. A stall recovers by itself, and it is typically a store outage
//! that stalls every instance at once: restarting them all would not help, and a restart
//! during the outage fails at boot.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

/// How many failed attempts in a row turn a retried step into a stall.
pub(crate) const ESCALATE_AFTER: u32 = 5;

/// The regen loop's health (module docs).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RegenHealth {
    /// The loop is applying changes as they come.
    Healthy,
    /// A step the loop cannot skip has failed [`ESCALATE_AFTER`] times in a row and is still
    /// being retried: the live state is behind the store until it succeeds.
    Stalled,
    /// The loop has ended: nothing keeps the derived state current any more.
    Ended,
}

impl RegenHealth {
    /// Whether the instance is serving current state (what the readiness probe asks).
    pub fn is_healthy(self) -> bool {
        self == Self::Healthy
    }
}

/// How many retried steps are stalled right now. Shared by the regen loop and the table
/// followers beside it; each stalled step holds one [`Stall`].
#[derive(Debug, Clone, Default)]
pub(crate) struct Stalls(Arc<AtomicUsize>);

impl Stalls {
    /// Whether any retried step is stalled.
    pub(crate) fn any(&self) -> bool {
        self.0.load(Ordering::SeqCst) > 0
    }

    /// Count one step as stalled until the returned [`Stall`] drops.
    pub(crate) fn stall(&self) -> Stall {
        self.0.fetch_add(1, Ordering::SeqCst);
        Stall(Arc::clone(&self.0))
    }
}

/// One stalled step, counted in [`Stalls`] while it lives.
#[derive(Debug)]
pub(crate) struct Stall(Arc<AtomicUsize>);

impl Drop for Stall {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stalls_count_until_each_one_drops() {
        let stalls = Stalls::default();
        assert!(!stalls.any());
        let first = stalls.clone().stall();
        let second = stalls.stall();
        drop(first);
        assert!(stalls.any(), "one step is still stalled");
        drop(second);
        assert!(!stalls.any());
    }
}
