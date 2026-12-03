//! The wall clock, as a value that can be swapped.
//!
//! Scheduled publishing compares "now" with a stored publish date in two places — the
//! admin save (is this date in the future, so the entry is Scheduled?) and the
//! [`ScheduledPublisher`](crate::ScheduledPublisher) firing a schedule (is it due
//! yet?). Both read the SAME [`Clock`], so a test can set the time instead of
//! sleeping through it, and production reads the system clock.

use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};

use ferropress_core::value::now_millis;

/// A source of "now", in epoch millis (UTC). Cheap to clone; clones share the source.
#[derive(Clone)]
pub struct Clock(Arc<dyn Fn() -> i64 + Send + Sync>);

impl Clock {
    /// The system clock.
    pub fn system() -> Self {
        Self(Arc::new(now_millis))
    }

    /// A clock that reads `now` from a shared, settable instant ([`ManualTime`]).
    pub fn manual(time: &ManualTime) -> Self {
        let at = Arc::clone(&time.0);
        Self(Arc::new(move || at.load(Ordering::SeqCst)))
    }

    /// The current instant, epoch millis.
    pub fn now_millis(&self) -> i64 {
        (self.0)()
    }
}

impl Default for Clock {
    fn default() -> Self {
        Self::system()
    }
}

impl std::fmt::Debug for Clock {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("Clock").field(&self.now_millis()).finish()
    }
}

/// A settable instant behind a [`Clock::manual`] clock: time moves only when told.
#[derive(Clone, Debug)]
pub struct ManualTime(Arc<AtomicI64>);

impl ManualTime {
    /// Start the clock at `millis`.
    pub fn at(millis: i64) -> Self {
        Self(Arc::new(AtomicI64::new(millis)))
    }

    /// Move the clock to `millis`.
    pub fn set(&self, millis: i64) {
        self.0.store(millis, Ordering::SeqCst);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_manual_clock_reads_what_it_was_set_to() {
        let time = ManualTime::at(5);
        let clock = Clock::manual(&time);
        assert_eq!(clock.now_millis(), 5);
        time.set(9);
        assert_eq!(clock.clone().now_millis(), 9);
    }
}
