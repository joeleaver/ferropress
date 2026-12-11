//! Trying a theme's live revision again when it may load later: its bytes are not stored yet,
//! or the server failed to check it (or its fallback).
//!
//! The attempts follow [`RetrySchedule`]: quickly at first ([`LOAD_RETRIES`]), as a writer
//! stores a revision's bytes right after its commit; then, for a revision the server still
//! fails to check, every [`HOST_BUSY_RETRY`] for as long as that lasts. A host failure says
//! nothing against the revision, so the instance never stops waiting for it: once the host
//! recovers it serves what every other instance serves, without waiting for the theme's next
//! change, a change-feed gap or a restart.
//!
//! Each theme has at most one chain of attempts ([`RetryChains`]): a change that starts a
//! new chain ends the one before it, so changes made while the host is down never pile up
//! chains that each try forever.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Duration;

use super::LiveThemes;

/// How long to wait before each of the first attempts at a live revision that may load later.
/// A writer stores the bytes right after its commit, so the first retry nearly always loads
/// it; the last of these, about a minute after the change, gives up on bytes that are still
/// missing and serves what loads.
pub(super) const LOAD_RETRIES: [Duration; 7] = [
    Duration::from_millis(200),
    Duration::from_millis(500),
    Duration::from_secs(1),
    Duration::from_secs(3),
    Duration::from_secs(8),
    Duration::from_secs(15),
    Duration::from_secs(30),
];

/// How long to wait between attempts once [`LOAD_RETRIES`] are spent, at a revision (or a
/// fallback) the server still fails to check.
pub(super) const HOST_BUSY_RETRY: Duration = Duration::from_secs(60);

/// When to try a waiting theme again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct RetrySchedule {
    /// The delay before each of the first attempts.
    pub(super) steps: Vec<Duration>,
    /// The delay before every attempt after them.
    pub(super) then: Duration,
}

impl Default for RetrySchedule {
    fn default() -> Self {
        Self {
            steps: LOAD_RETRIES.to_vec(),
            then: HOST_BUSY_RETRY,
        }
    }
}

impl RetrySchedule {
    /// The delay before the `attempt`th retry (counted from 0).
    pub(super) fn delay(&self, attempt: usize) -> Duration {
        self.steps.get(attempt).copied().unwrap_or(self.then)
    }

    /// Whether the `attempt`th retry is the last of the [`steps`](Self::steps) or later: the
    /// attempt that gives up on a revision whose bytes are still missing. Only a revision the
    /// server fails to check is waited for after it.
    pub(super) fn gives_up(&self, attempt: usize) -> bool {
        attempt + 1 >= self.steps.len()
    }
}

/// The current chain of retries of each theme: a newer chain ends an older one.
#[derive(Debug, Default)]
pub(super) struct RetryChains {
    /// theme id → the ticket of its current chain, and the next ticket to hand out.
    current: Mutex<(HashMap<String, u64>, u64)>,
}

impl RetryChains {
    fn lock(&self) -> std::sync::MutexGuard<'_, (HashMap<String, u64>, u64)> {
        self.current
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Start a chain for `theme_id`, ending any chain it had. Returns the new chain's ticket.
    pub(super) fn start(&self, theme_id: &str) -> u64 {
        let mut current = self.lock();
        let ticket = current.1;
        current.1 += 1;
        current.0.insert(theme_id.to_owned(), ticket);
        ticket
    }

    /// Whether `ticket` is still `theme_id`'s current chain.
    pub(super) fn is_current(&self, theme_id: &str, ticket: u64) -> bool {
        self.lock().0.get(theme_id) == Some(&ticket)
    }

    /// End `theme_id`'s chain `ticket`, unless a newer one has started.
    pub(super) fn end(&self, theme_id: &str, ticket: u64) {
        let mut current = self.lock();
        if current.0.get(theme_id) == Some(&ticket) {
            current.0.remove(theme_id);
        }
    }

    /// End whatever chain `theme_id` has: what it waited for is served.
    pub(super) fn stop(&self, theme_id: &str) {
        self.lock().0.remove(theme_id);
    }
}

impl LiveThemes {
    /// Try `theme_id` again after the `attempt`th delay of the schedule, as the theme's only
    /// chain of retries.
    pub(super) fn retry_later(&self, theme_id: String, attempt: usize) {
        let schedule = self.retry_schedule();
        let delay = schedule.delay(attempt);
        if attempt < schedule.steps.len() {
            tracing::info!(theme = %theme_id, attempt, ?delay, "the live theme revision may load later; trying again");
        } else {
            tracing::warn!(theme = %theme_id, attempt, ?delay, "the server still fails to check the theme's live revision; keeping what is served and trying again");
        }
        let ticket = self.retries.start(&theme_id);
        let live = self.clone();
        tokio::spawn(async move {
            tokio::time::sleep(delay).await;
            if !live.retries.is_current(&theme_id, ticket) {
                // A later change started a chain of its own.
                return;
            }
            #[cfg(test)]
            live.retries_run
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            if let Err(e) = live.refresh_attempt(&theme_id, Some(attempt)).await {
                // The store could not be reached: nothing was decided, so keep trying.
                tracing::error!(theme = %theme_id, error = %e, "loading the live theme revision again failed");
                if live.retries.is_current(&theme_id, ticket) {
                    live.retry_later(theme_id, attempt + 1);
                    return;
                }
            }
            // Still current only if that attempt neither served nor scheduled another.
            live.retries.end(&theme_id, ticket);
        });
    }

    /// The schedule [`Self::retry_later`] follows: [`RetrySchedule::default`], or in tests
    /// the one [`Self::set_retry_schedule`] set.
    pub(super) fn retry_schedule(&self) -> RetrySchedule {
        #[cfg(test)]
        {
            self.retry_schedule
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .clone()
        }
        #[cfg(not(test))]
        {
            RetrySchedule::default()
        }
    }

    /// Retry on `schedule` from now on.
    #[cfg(test)]
    pub(super) fn set_retry_schedule(&self, schedule: RetrySchedule) {
        *self
            .retry_schedule
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = schedule;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_schedule_keeps_trying_at_its_cap_after_its_steps() {
        let schedule = RetrySchedule::default();
        assert_eq!(schedule.delay(0), LOAD_RETRIES[0]);
        assert_eq!(schedule.delay(LOAD_RETRIES.len() - 1), LOAD_RETRIES[6]);
        assert_eq!(schedule.delay(LOAD_RETRIES.len()), HOST_BUSY_RETRY);
        assert_eq!(schedule.delay(1_000), HOST_BUSY_RETRY);
        assert!(!schedule.gives_up(LOAD_RETRIES.len() - 2));
        assert!(schedule.gives_up(LOAD_RETRIES.len() - 1));
        assert!(schedule.gives_up(LOAD_RETRIES.len() + 5));
    }

    /// A new chain ends the one before it, for its own theme only; a chain ends itself only
    /// while it is current.
    #[test]
    fn a_new_chain_ends_the_one_before_it() {
        let chains = RetryChains::default();
        let first = chains.start("a");
        let other = chains.start("b");
        assert!(chains.is_current("a", first));
        let second = chains.start("a");
        assert!(!chains.is_current("a", first), "the older chain is over");
        assert!(chains.is_current("a", second));
        assert!(
            chains.is_current("b", other),
            "another theme's chain goes on"
        );

        chains.end("a", first);
        assert!(chains.is_current("a", second), "a stale chain ends nothing");
        chains.end("a", second);
        assert!(!chains.is_current("a", second));

        chains.stop("b");
        assert!(!chains.is_current("b", other));
    }
}
