//! Cancelling a running import. Whoever cancels sets the import's [`Stop`]; the run
//! looks at it between objects, never in the middle of one, so every object is either
//! written with its record or not touched at all. What came before stays, recorded,
//! and running the export again picks up from there (re-runs are idempotent). A media
//! download under way when the stop comes is dropped at once: nothing of it has been
//! written yet.

use std::sync::Mutex;

use tokio::sync::watch;

/// A request to stop one import, and who made it.
#[derive(Debug)]
pub struct Stop {
    by: Mutex<Option<String>>,
    signal: watch::Sender<bool>,
}

impl Default for Stop {
    fn default() -> Self {
        Stop {
            by: Mutex::new(None),
            signal: watch::Sender::new(false),
        }
    }
}

impl Stop {
    /// Ask the import to stop, as `by` (a login name). The first request is the one
    /// kept; a later one changes nothing.
    pub fn request(&self, by: &str) {
        let mut who = self.by.lock().unwrap_or_else(|e| e.into_inner());
        if who.is_none() {
            *who = Some(by.to_owned());
        }
        drop(who);
        self.signal.send_replace(true);
    }

    /// Whether a stop was asked for.
    pub fn requested(&self) -> bool {
        *self.signal.borrow()
    }

    /// Who asked for the stop, if anyone has.
    pub fn by(&self) -> Option<String> {
        self.by.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Wait until a stop is asked for (at once when it already was).
    pub async fn wait(&self) {
        let mut rx = self.signal.subscribe();
        // The sender is `self`, so it outlives this wait: it ends only with a stop.
        let _ = rx.wait_for(|stop| *stop).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn the_first_request_is_kept_and_wakes_a_waiter() {
        let stop = std::sync::Arc::new(Stop::default());
        assert!(!stop.requested());
        let waiter = tokio::spawn({
            let stop = stop.clone();
            async move { stop.wait().await }
        });
        stop.request("jane");
        stop.request("joe");
        waiter.await.unwrap();
        assert!(stop.requested());
        assert_eq!(stop.by().as_deref(), Some("jane"));
        // A wait that starts after the stop ends at once.
        stop.wait().await;
    }
}
