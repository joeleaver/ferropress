//! Retrying a theme render the host failed, not the theme.
//!
//! A render can fail on the host's account rather than the templates': it stalled past
//! [`SandboxLimits::render_wall_time`](ferropress_theme::SandboxLimits::render_wall_time) with
//! CPU budget to spare ([`ThemeError::Stalled`]), the render queue was full
//! ([`ThemeError::Overloaded`]), or the render pool could not start ([`ThemeError::Worker`]).
//! Another set of templates would meet the same failure, so it says nothing about the theme
//! revision being checked. The loader's smoke renders and the validation gate's page renders
//! therefore try such a render again, a bounded number of times ([`HOST_RETRY_DELAYS`]), and
//! when it still fails report a host failure instead of a fault of the revision. Live serving
//! does not retry a request's render: it serves the error page at once (see
//! [`ThemeError::is_template_fault`]).

use std::future::Future;
use std::time::Duration;

use ferropress_theme::ThemeError;

/// How long to wait before each further attempt at a render the host failed: three attempts
/// in all. A queue backed up or a host paused for a moment has usually cleared within a
/// second; a host stalled for longer is reported as such.
pub(crate) const HOST_RETRY_DELAYS: [Duration; 2] =
    [Duration::from_millis(200), Duration::from_secs(1)];

/// How many times a render the host keeps failing is tried, the first attempt included.
pub(crate) const HOST_ATTEMPTS: usize = HOST_RETRY_DELAYS.len() + 1;

/// Whether `error` is the host's failure rather than the templates': the render stalled, was
/// refused for a full queue, or found no render pool to run on.
pub(crate) fn is_host_failure(error: &ThemeError) -> bool {
    !error.is_template_fault()
}

/// Run `attempt`, and again after each of [`HOST_RETRY_DELAYS`] while `host_failed` says its
/// outcome is the host's failure. Returns the first outcome that is not, or the last one.
/// Blocks the calling thread while it waits.
pub(crate) fn retry_blocking<T>(
    mut attempt: impl FnMut() -> T,
    host_failed: impl Fn(&T) -> bool,
) -> T {
    let mut outcome = attempt();
    for delay in HOST_RETRY_DELAYS {
        if !host_failed(&outcome) {
            break;
        }
        std::thread::sleep(delay);
        outcome = attempt();
    }
    outcome
}

/// [`retry_blocking`] for async callers: waits on Tokio's timer instead of blocking.
pub(crate) async fn retry_async<T, Fut>(
    mut attempt: impl FnMut() -> Fut,
    host_failed: impl Fn(&T) -> bool,
) -> T
where
    Fut: Future<Output = T>,
{
    let mut outcome = attempt().await;
    for delay in HOST_RETRY_DELAYS {
        if !host_failed(&outcome) {
            break;
        }
        tokio::time::sleep(delay).await;
        outcome = attempt().await;
    }
    outcome
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::time::Duration;

    use ferropress_theme::{SandboxLimits, ThemeEngine, ThemeError};

    use super::*;

    /// An engine holding one template `t`, whose wall-clock limit is `wall`. With a zero limit
    /// every render's deadline has passed before a pool thread takes it, so the pool answers
    /// it with [`ThemeError::Stalled`]: a real stall, every time.
    fn engine(wall: Duration) -> ThemeEngine {
        let mut engine = ThemeEngine::new(SandboxLimits {
            render_wall_time: wall,
            ..SandboxLimits::default()
        });
        engine
            .add_template("t".to_owned(), "ok".to_owned())
            .expect("add_template");
        engine
    }

    fn stalling() -> ThemeEngine {
        engine(Duration::ZERO)
    }

    fn healthy() -> ThemeEngine {
        engine(SandboxLimits::default().render_wall_time)
    }

    fn render(engine: &ThemeEngine) -> Result<String, ThemeError> {
        engine.render("t", &serde_json::json!({}))
    }

    fn host_failed(outcome: &Result<String, ThemeError>) -> bool {
        outcome.as_ref().is_err_and(is_host_failure)
    }

    #[test]
    fn a_stall_and_a_full_queue_are_host_failures_and_a_template_error_is_not() {
        let stalled = render(&stalling()).expect_err("a zero wall-clock limit stalls");
        assert!(matches!(stalled, ThemeError::Stalled { .. }), "{stalled:?}");
        assert!(is_host_failure(&stalled));
        assert!(is_host_failure(&ThemeError::Overloaded {
            template: "t".to_owned(),
            capacity: 1,
        }));
        let mut broken = healthy();
        broken
            .add_template("bad".to_owned(), "{{ nope() }}".to_owned())
            .expect("compiles");
        let fault = broken
            .render("bad", &serde_json::json!({}))
            .expect_err("fails");
        assert!(!is_host_failure(&fault), "{fault:?}");
    }

    /// A render the host stalled once is tried again, and its second, healthy attempt counts.
    #[test]
    fn a_stall_that_clears_is_retried_until_it_renders() {
        let (stalling, healthy) = (stalling(), healthy());
        let attempts = Cell::new(0);
        let outcome = retry_blocking(
            || {
                attempts.set(attempts.get() + 1);
                render(if attempts.get() == 1 {
                    &stalling
                } else {
                    &healthy
                })
            },
            host_failed,
        );
        assert_eq!(outcome.expect("the retry renders"), "ok");
        assert_eq!(attempts.get(), 2);
    }

    /// A stall that does not clear is tried [`HOST_ATTEMPTS`] times, and its last stall is the
    /// outcome.
    #[test]
    fn a_stall_that_persists_is_tried_a_bounded_number_of_times() {
        let stalling = stalling();
        let attempts = Cell::new(0);
        let outcome = retry_blocking(
            || {
                attempts.set(attempts.get() + 1);
                render(&stalling)
            },
            host_failed,
        );
        assert!(
            matches!(outcome, Err(ThemeError::Stalled { .. })),
            "{outcome:?}"
        );
        assert_eq!(attempts.get(), HOST_ATTEMPTS);
    }

    /// A template's own failure is not retried.
    #[test]
    fn a_template_fault_is_not_retried() {
        let mut broken = healthy();
        broken
            .add_template("bad".to_owned(), "{{ nope() }}".to_owned())
            .expect("compiles");
        let attempts = Cell::new(0);
        let outcome = retry_blocking(
            || {
                attempts.set(attempts.get() + 1);
                broken.render("bad", &serde_json::json!({}))
            },
            host_failed,
        );
        assert!(outcome.is_err());
        assert_eq!(attempts.get(), 1);
    }

    #[tokio::test]
    async fn the_async_retry_retries_a_stall_until_it_renders() {
        let (stalling, healthy) = (stalling(), healthy());
        let ctx = serde_json::json!({});
        let attempts = Cell::new(0);
        let outcome = retry_async(
            || {
                attempts.set(attempts.get() + 1);
                let engine = if attempts.get() < HOST_ATTEMPTS {
                    &stalling
                } else {
                    &healthy
                };
                engine.render_async("t", &ctx)
            },
            host_failed,
        )
        .await;
        assert_eq!(outcome.expect("the last attempt renders"), "ok");
        assert_eq!(attempts.get(), HOST_ATTEMPTS);
    }
}
