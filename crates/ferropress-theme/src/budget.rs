//! The out-of-engine half of the theme sandbox: every render runs on the [render
//! pool](crate::pool), so the caller can stop waiting when [`SandboxLimits::render_timeout`]
//! passes, and writes into a [`BudgetWriter`] that enforces the output cap as bytes arrive and
//! stops the render once the caller has given up on it.
//!
//! A thread cannot be killed, so a timed-out render is told to stop rather than stopped: the
//! writer refuses its next write to the page, and the fuel budget bounds how long it can run
//! without writing. Neither leaves the caller waiting past its budget.

use std::future::Future;
use std::io;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::Instant;

use minijinja::{Environment, ErrorKind, Value};
use tokio::sync::oneshot;

use crate::pool::{self, Job, Reply};
use crate::{SandboxLimits, ThemeError};

/// Render `template` from `env` with `ctx` on the render pool within `limits`, blocking the
/// calling thread until the result or the deadline.
pub(crate) fn render_blocking(
    env: &Arc<Environment<'static>>,
    template: &str,
    ctx: Value,
    limits: &SandboxLimits,
) -> Result<String, ThemeError> {
    let deadline = Instant::now() + limits.render_timeout;
    let abandoned = Arc::new(AtomicBool::new(false));
    // Capacity 1: the pool's single send never blocks, even when nobody receives it.
    let (tx, rx) = mpsc::sync_channel(1);
    pool::submit(job(
        env,
        template,
        ctx,
        limits,
        deadline,
        &abandoned,
        Reply::Blocking(tx),
    ))?;
    match rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
        Ok(result) => result,
        Err(RecvTimeoutError::Timeout) => {
            abandoned.store(true, Ordering::Relaxed);
            Err(timeout(template, limits))
        }
        // The pool dropped the reply without sending: the render panicked past `catch_unwind`.
        Err(RecvTimeoutError::Disconnected) => Err(ThemeError::WorkerPanicked {
            template: template.to_owned(),
        }),
    }
}

/// Queue `template` on the render pool within `limits` and return a future for its result,
/// which awaits it until the deadline without blocking the runtime. Dropping the future
/// abandons the render (a request whose client went away stops spending the pool).
///
/// The future needs a Tokio runtime with its timer enabled.
pub(crate) fn render_async(
    env: &Arc<Environment<'static>>,
    template: &str,
    ctx: Value,
    limits: &SandboxLimits,
) -> impl Future<Output = Result<String, ThemeError>> + Send + 'static {
    let deadline = Instant::now() + limits.render_timeout;
    let abandoned = Arc::new(AtomicBool::new(false));
    let (tx, rx) = oneshot::channel();
    let submitted = pool::submit(job(
        env,
        template,
        ctx,
        limits,
        deadline,
        &abandoned,
        Reply::Async(tx),
    ));
    let template = template.to_owned();
    let limits = limits.clone();
    // Armed now, not at first poll, so a future dropped before it is ever polled still
    // abandons its queued render.
    let mut guard = AbandonOnDrop(Some(abandoned));
    async move {
        if let Err(refused) = submitted {
            guard.disarm();
            return Err(refused);
        }
        let waited = tokio::time::timeout_at(tokio::time::Instant::from_std(deadline), rx).await;
        match waited {
            Ok(Ok(result)) => {
                guard.disarm();
                result
            }
            Ok(Err(_)) => {
                guard.disarm();
                Err(ThemeError::WorkerPanicked { template })
            }
            // The guard marks the render abandoned as it drops.
            Err(_elapsed) => Err(timeout(&template, &limits)),
        }
    }
}

/// Marks a render abandoned when dropped while still armed: on a timeout, or when the future
/// awaiting the render is dropped before it finishes.
struct AbandonOnDrop(Option<Arc<AtomicBool>>);

impl AbandonOnDrop {
    /// The render finished (or was never queued): dropping the guard no longer abandons it.
    fn disarm(&mut self) {
        self.0 = None;
    }
}

impl Drop for AbandonOnDrop {
    fn drop(&mut self) {
        if let Some(abandoned) = &self.0 {
            abandoned.store(true, Ordering::Relaxed);
        }
    }
}

/// A pool job for one render.
fn job(
    env: &Arc<Environment<'static>>,
    template: &str,
    ctx: Value,
    limits: &SandboxLimits,
    deadline: Instant,
    abandoned: &Arc<AtomicBool>,
    reply: Reply,
) -> Job {
    Job {
        env: Arc::clone(env),
        template: template.to_owned(),
        ctx,
        max_output_bytes: limits.max_output_bytes,
        abandoned: Arc::clone(abandoned),
        deadline,
        limit: limits.render_timeout,
        reply,
    }
}

/// The error for a render that missed its deadline.
fn timeout(template: &str, limits: &SandboxLimits) -> ThemeError {
    ThemeError::Timeout {
        template: template.to_owned(),
        limit: limits.render_timeout,
    }
}

/// The worker's half: render into a [`BudgetWriter`] and turn the outcome into a typed result.
pub(crate) fn render_on_worker(
    env: &Environment<'static>,
    name: &str,
    ctx: Value,
    max_output_bytes: usize,
    abandoned: &AtomicBool,
) -> Result<String, ThemeError> {
    let tmpl = env.get_template(name)?;
    let mut out = BudgetWriter {
        buf: Vec::new(),
        max_output_bytes,
        abandoned,
        over_cap: false,
    };
    match tmpl.render_captured_to(ctx, &mut out) {
        Ok(_) => String::from_utf8(out.buf).map_err(|_| {
            // MiniJinja writes whole `str`s, so this cannot happen; refuse rather than emit
            // bytes that are not text if it ever does.
            ThemeError::Template(minijinja::Error::new(
                ErrorKind::WriteFailure,
                "the render produced bytes that are not UTF-8",
            ))
        }),
        Err(_) if out.over_cap => Err(ThemeError::OutputTooLarge {
            template: name.to_owned(),
            limit: max_output_bytes,
        }),
        Err(e) if e.kind() == ErrorKind::OutOfFuel => Err(ThemeError::OutOfFuel {
            template: name.to_owned(),
            limit: env.fuel().unwrap_or_default(),
        }),
        Err(e) => Err(ThemeError::Template(e)),
    }
}

/// The render's output sink. It refuses a write that would take the page past the output cap
/// (so an oversized page is never buffered in full here) and any write after the caller has given
/// up on the render (so a timed-out worker stops at its next write to the page). Output
/// MiniJinja captures inside the template (a `{% set %}` block, a macro body) does not pass
/// through here until it is emitted; fuel is what bounds that.
struct BudgetWriter<'a> {
    buf: Vec<u8>,
    max_output_bytes: usize,
    abandoned: &'a AtomicBool,
    /// Set when a write was refused for the output cap, so the error can say so.
    over_cap: bool,
}

impl io::Write for BudgetWriter<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if self.abandoned.load(Ordering::Relaxed) {
            return Err(io::Error::other("the render ran past its time budget"));
        }
        if self.buf.len().saturating_add(bytes.len()) > self.max_output_bytes {
            self.over_cap = true;
            return Err(io::Error::other("the render exceeded the output cap"));
        }
        self.buf.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
