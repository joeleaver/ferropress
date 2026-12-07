//! Runtime failures waiting to be reported (theme-editing design, section 4.4): a request
//! that fell back is counted here at once, and [`LiveThemes::report_failures`] writes the
//! counts to each theme's `ThemeState` at most once a minute.
//!
//! [`LiveThemes::report_failures`]: super::LiveThemes::report_failures

use std::collections::BTreeMap;
use std::time::Duration;

use parking_lot::Mutex;
use tokio::sync::Notify;

use crate::themes::stored::RuntimeFailures;

/// How often an instance writes its runtime failures to the store, at most.
pub const REPORT_INTERVAL: Duration = Duration::from_secs(60);

/// This instance's runtime failures not yet written, by theme.
#[derive(Default)]
pub struct FailureLog {
    pending: Mutex<BTreeMap<String, RuntimeFailures>>,
    /// Woken by every [`record`](Self::record), so the reporter sleeps while nothing fails.
    recorded: Notify,
}

impl FailureLog {
    /// Count one request to `path` that `revision` of `theme_id` failed to render with
    /// `error`, and that `fallback` served.
    pub(crate) fn record(
        &self,
        theme_id: &str,
        revision: u64,
        fallback: u64,
        path: &str,
        error: &str,
    ) {
        let failure = RuntimeFailures {
            revision,
            fallback,
            count: 1,
            last_path: path.to_owned(),
            last_error: error.to_owned(),
            last_at: crate::themes::stored::now_ms(),
        };
        self.add(theme_id, failure);
        self.recorded.notify_one();
    }

    /// Fold `failures` into what waits for `theme_id`. Reports about different revisions
    /// keep the newer revision's: only the live revision's failures are reported, and a
    /// revision number only grows (a report put back after a failed write must not replace
    /// one recorded since about a newer live revision).
    pub(super) fn add(&self, theme_id: &str, failures: RuntimeFailures) {
        let mut pending = self.pending.lock();
        let merged = match pending.remove(theme_id) {
            Some(waiting) if waiting.revision > failures.revision => waiting,
            Some(waiting) if waiting.revision == failures.revision => RuntimeFailures {
                count: waiting.count.saturating_add(failures.count),
                ..if failures.last_at >= waiting.last_at {
                    failures
                } else {
                    waiting
                }
            },
            _ => failures,
        };
        pending.insert(theme_id.to_owned(), merged);
    }

    /// Everything waiting, leaving nothing.
    pub(super) fn take(&self) -> BTreeMap<String, RuntimeFailures> {
        std::mem::take(&mut *self.pending.lock())
    }

    /// Wait until something is recorded (at once if something already waits).
    pub(super) async fn recorded(&self) {
        if !self.pending.lock().is_empty() {
            return;
        }
        self.recorded.notified().await;
    }

    /// What waits for `theme_id`, for tests.
    #[cfg(test)]
    pub(crate) fn pending(&self, theme_id: &str) -> Option<RuntimeFailures> {
        self.pending.lock().get(theme_id).cloned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn failure(revision: u64, count: u64, at: i64) -> RuntimeFailures {
        RuntimeFailures {
            revision,
            fallback: revision - 1,
            count,
            last_path: format!("/at-{at}"),
            last_error: "boom".to_owned(),
            last_at: at,
        }
    }

    #[test]
    fn counts_for_one_revision_add_up_keeping_the_latest_failure() {
        let log = FailureLog::default();
        log.add("t", failure(2, 1, 20));
        log.add("t", failure(2, 3, 10));
        let pending = log.pending("t").expect("pending");
        assert_eq!((pending.count, pending.last_at), (4, 20));
    }

    /// A report put back after a failed write must not replace one recorded since about a
    /// newer live revision, whichever order they arrive in.
    #[test]
    fn the_newer_revision_wins() {
        let log = FailureLog::default();
        log.add("t", failure(3, 1, 30));
        log.add("t", failure(2, 5, 20));
        assert_eq!(
            log.pending("t").map(|f| (f.revision, f.count)),
            Some((3, 1))
        );
        log.add("t", failure(4, 2, 40));
        assert_eq!(
            log.pending("t").map(|f| (f.revision, f.count)),
            Some((4, 2))
        );
    }
}
