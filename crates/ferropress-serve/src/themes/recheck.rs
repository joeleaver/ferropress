//! Theme development mode: run the theme base check again after every reload of the themes
//! dir (`docs/design/theme-editing.md`, section 3.8), and retry one that failed.
//!
//! [`recheck_after_reloads`] runs one task for the life of the process. It waits for the
//! theme watcher's signal, runs the check, and waits again. A check never runs beside
//! another: reloads signalled while one runs fold into one more check after it, which sees
//! the folders as they are by then.
//!
//! A check that fails (the store was unreachable, another instance kept moving a theme) is
//! tried again by itself after a delay that doubles from [`Backoff::first`] up to
//! [`Backoff::max`], and goes on being retried until it passes. A reload while a retry waits
//! runs the check at once and starts the delays over. Waiting for the next edit instead
//! would leave the stored live revision behind the files on disk, with nothing on screen to
//! say why, until the developer happened to save again. A check that failed before the task
//! started (the one at boot) is retried the same way.
//!
//! Outside theme development mode nothing reloads the themes dir, and a failed check is not
//! retried, except when the server failed to check some theme folder (its smoke renders
//! stalled: the host's failure, not the folder's). [`retry_until_passes`] then runs the check
//! again with the same backoff until it passes, and ends.

use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::Notify;
use tokio::task::JoinHandle;

/// The delays between retries of a failed check.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Backoff {
    /// The delay before the first retry.
    pub first: Duration,
    /// The longest delay; each retry doubles the last until it reaches this.
    pub max: Duration,
}

impl Default for Backoff {
    fn default() -> Self {
        Self {
            first: Duration::from_secs(1),
            max: Duration::from_secs(60),
        }
    }
}

impl Backoff {
    /// The delay after a failed check: [`first`](Self::first) after a check a reload started
    /// (`last` is `None`), else double the `last` delay, up to [`max`](Self::max).
    fn next(self, last: Option<Duration>) -> Duration {
        match last {
            None => self.first,
            Some(last) => last.saturating_mul(2).min(self.max),
        }
    }
}

/// Run `check` after every signal on `reloaded` (module docs), retrying a failed one with
/// `backoff`. `check` returns whether it passed; it logs its own failures. `failed_at_start`
/// says the check the caller ran before (at boot) failed, so the first retry comes after
/// [`Backoff::first`] without waiting for a reload. The task runs until it is aborted.
pub fn recheck_after_reloads<F, Fut>(
    reloaded: Arc<Notify>,
    backoff: Backoff,
    failed_at_start: bool,
    mut check: F,
) -> JoinHandle<()>
where
    F: FnMut() -> Fut + Send + 'static,
    Fut: Future<Output = bool> + Send,
{
    tokio::spawn(async move {
        // The delay before the pending retry, if the last check failed.
        let mut retry: Option<Duration> = failed_at_start.then_some(backoff.first);
        loop {
            // Whether the delay of a retry (not a reload) started this check.
            let retrying = match retry {
                None => {
                    reloaded.notified().await;
                    false
                }
                Some(delay) => tokio::select! {
                    () = reloaded.notified() => false,
                    () = tokio::time::sleep(delay) => true,
                },
            };
            if check().await {
                retry = None;
                continue;
            }
            let delay = backoff.next(retry.filter(|_| retrying));
            tracing::warn!(
                ?delay,
                "--theme-dev: the theme base check failed; trying again after a delay"
            );
            retry = Some(delay);
        }
    })
}

/// Run `check` after a delay, and again after each delay of `backoff` until it passes
/// (`check` returns whether it did, and logs its own failures); then the task ends. For a
/// check that failed only because the server failed to check some theme folder, outside
/// theme development mode: the folder is retried until the host recovers.
pub fn retry_until_passes<F, Fut>(backoff: Backoff, mut check: F) -> JoinHandle<()>
where
    F: FnMut() -> Fut + Send + 'static,
    Fut: Future<Output = bool> + Send,
{
    tokio::spawn(async move {
        let mut delay = backoff.next(None);
        loop {
            tokio::time::sleep(delay).await;
            if check().await {
                return;
            }
            delay = backoff.next(Some(delay));
            tracing::warn!(
                ?delay,
                "the server still fails to check some theme folders; trying again after a delay"
            );
        }
    })
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use tokio::time::Instant;

    use super::*;

    const BACKOFF: Backoff = Backoff {
        first: Duration::from_secs(1),
        max: Duration::from_secs(4),
    };

    /// A check that records when it ran, fails for the results `script` lists (then passes),
    /// and takes `runs_for` each time.
    #[derive(Clone)]
    struct Script {
        started: Instant,
        script: Arc<Mutex<Vec<bool>>>,
        ran_at: Arc<Mutex<Vec<Duration>>>,
        running: Arc<Mutex<bool>>,
        runs_for: Duration,
    }

    impl Script {
        fn new(script: &[bool], runs_for: Duration) -> Self {
            Self {
                started: Instant::now(),
                script: Arc::new(Mutex::new(script.iter().rev().copied().collect())),
                ran_at: Arc::new(Mutex::new(Vec::new())),
                running: Arc::new(Mutex::new(false)),
                runs_for,
            }
        }

        fn spawn(&self, reloaded: &Arc<Notify>) -> JoinHandle<()> {
            self.spawn_after(reloaded, false)
        }

        /// [`Self::spawn`], after a check the caller ran that failed if `failed_at_start`.
        fn spawn_after(&self, reloaded: &Arc<Notify>, failed_at_start: bool) -> JoinHandle<()> {
            let script = self.clone();
            recheck_after_reloads(Arc::clone(reloaded), BACKOFF, failed_at_start, move || {
                let script = script.clone();
                async move {
                    {
                        let mut running = script.running.lock().unwrap();
                        assert!(!*running, "two checks ran at once");
                        *running = true;
                    }
                    script.ran_at.lock().unwrap().push(script.started.elapsed());
                    tokio::time::sleep(script.runs_for).await;
                    *script.running.lock().unwrap() = false;
                    script.script.lock().unwrap().pop().unwrap_or(true)
                }
            })
        }

        /// When each check started, in whole seconds since the script was made.
        fn ran_at(&self) -> Vec<u64> {
            self.ran_at
                .lock()
                .unwrap()
                .iter()
                .map(|d| d.as_secs())
                .collect()
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_failed_check_is_retried_with_growing_delays_until_it_passes() {
        let reloaded = Arc::new(Notify::new());
        let script = Script::new(&[false, false, false, false], Duration::ZERO);
        let task = script.spawn(&reloaded);
        reloaded.notify_one();
        tokio::time::sleep(Duration::from_secs(60)).await;
        // Fails at 0, retried after 1 s, 2 s, 4 s, then 4 s (the cap), when it passes;
        // nothing more runs without a reload.
        assert_eq!(script.ran_at(), [0, 1, 3, 7, 11]);
        task.abort();
    }

    #[tokio::test(start_paused = true)]
    async fn a_check_that_failed_before_the_loop_started_is_retried_without_a_reload() {
        let reloaded = Arc::new(Notify::new());
        let script = Script::new(&[false], Duration::ZERO);
        let task = script.spawn_after(&reloaded, true);
        tokio::time::sleep(Duration::from_secs(60)).await;
        // Retried after 1 s (fails), then 2 s later (passes); nothing more without a reload.
        assert_eq!(script.ran_at(), [1, 3]);
        task.abort();
    }

    #[tokio::test(start_paused = true)]
    async fn retry_until_passes_backs_off_and_ends_once_the_check_passes() {
        let script = Script::new(&[false, false, false, false], Duration::ZERO);
        let runs = script.clone();
        let task = retry_until_passes(BACKOFF, move || {
            let script = runs.clone();
            async move {
                script.ran_at.lock().unwrap().push(script.started.elapsed());
                script.script.lock().unwrap().pop().unwrap_or(true)
            }
        });
        tokio::time::sleep(Duration::from_secs(60)).await;
        // After 1 s, then 2 s, 4 s and 4 s (the cap) later, when it passes and the task ends.
        assert_eq!(script.ran_at(), [1, 3, 7, 11, 15]);
        assert!(task.is_finished());
    }

    #[tokio::test(start_paused = true)]
    async fn a_reload_while_a_retry_waits_checks_at_once_and_starts_the_delays_over() {
        let reloaded = Arc::new(Notify::new());
        let script = Script::new(&[false, false, false], Duration::ZERO);
        let task = script.spawn(&reloaded);
        reloaded.notify_one();
        tokio::time::sleep(Duration::from_millis(1500)).await;
        // Checks ran at 0 (failed) and 1 (failed, next retry at 3); a reload at 1.5 runs one
        // at once (fails), whose retry comes 1 s later and passes.
        reloaded.notify_one();
        tokio::time::sleep(Duration::from_secs(60)).await;
        let ran: Vec<u128> = script
            .ran_at
            .lock()
            .unwrap()
            .iter()
            .map(Duration::as_millis)
            .collect();
        assert_eq!(ran, [0, 1000, 1500, 2500]);
        task.abort();
    }

    #[tokio::test(start_paused = true)]
    async fn reloads_during_a_check_fold_into_one_more_and_never_overlap() {
        let reloaded = Arc::new(Notify::new());
        let script = Script::new(&[], Duration::from_secs(5));
        let task = script.spawn(&reloaded);
        reloaded.notify_one();
        tokio::time::sleep(Duration::from_secs(1)).await;
        for _ in 0..3 {
            reloaded.notify_one();
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
        tokio::time::sleep(Duration::from_secs(60)).await;
        assert_eq!(script.ran_at(), [0, 5], "one check for the three reloads");
        task.abort();
    }
}
