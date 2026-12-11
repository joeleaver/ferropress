//! The out-of-engine half of the theme sandbox: every render runs on the [render
//! pool](crate::pool) while its caller watches its budget, and writes into a [`BudgetWriter`]
//! that enforces the output cap as bytes arrive and stops the render once the caller has given
//! up on it.
//!
//! The caller enforces two limits ([`SandboxLimits`]):
//!
//! * **CPU time** ([`SandboxLimits::render_cpu_time`]): the CPU time of the pool thread running
//!   the render, from when the render started there ([`crate::cpu_clock`]). This is the
//!   template's budget; running it out is [`ThemeError::Timeout`], the template's fault.
//! * **Wall-clock time** ([`SandboxLimits::render_wall_time`]), from submission: the backstop
//!   that keeps a caller from waiting forever on a render the host never runs (a queue backed
//!   up, a stalled VM). Running it out with CPU budget to spare is [`ThemeError::Stalled`],
//!   the host's fault.
//!
//! A thread's CPU time can only advance as fast as wall-clock time, so the caller sleeps until
//! the render could at the earliest have used its budget, reads the thread's CPU clock, and
//! sleeps again for what is left; before the render starts it looks every budget's length.
//! The result, when it comes, wakes the caller at once.
//!
//! A thread cannot be killed, so a render past a limit is told to stop rather than stopped: the
//! writer refuses its next write to the page, and the fuel budget bounds how long it can run
//! without writing. Neither leaves the caller waiting past its limit.

use std::future::Future;
use std::io;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, TryRecvError};
use std::time::{Duration, Instant};

use minijinja::{Environment, ErrorKind, Value};
use tokio::sync::oneshot;

use crate::pool::{Job, Pool, RenderWatch, Reply};
use crate::{SandboxLimits, ThemeError};

/// The shortest the caller sleeps between looks at a running render's CPU clock, so a render
/// right at its budget is not polled in a spin.
const MIN_LOOK_INTERVAL: Duration = Duration::from_millis(1);

/// Render `template` from `env` with `ctx` on `pool` within `limits`, blocking the calling
/// thread until the result or a limit.
pub(crate) fn render_blocking(
    pool: &Pool,
    env: &Arc<Environment<'static>>,
    template: &str,
    ctx: Value,
    limits: &SandboxLimits,
) -> Result<String, ThemeError> {
    let wall_deadline = Instant::now() + limits.render_wall_time;
    let watch = Arc::new(RenderWatch::default());
    // Capacity 1: the pool's single send never blocks, even when nobody receives it.
    let (tx, rx) = mpsc::sync_channel(1);
    pool.submit(job(
        env,
        template,
        ctx,
        limits,
        wall_deadline,
        &watch,
        Reply::Blocking(tx),
    ))?;
    loop {
        let until = match look(&watch, limits, wall_deadline, template) {
            Look::Wait(until) => until,
            Look::Over(error) => {
                // A result that came in as the limit passed still counts.
                return match rx.try_recv() {
                    Ok(result) => result,
                    Err(TryRecvError::Empty) => {
                        watch.abandoned.store(true, Ordering::Relaxed);
                        Err(error)
                    }
                    Err(TryRecvError::Disconnected) => Err(panicked(template)),
                };
            }
        };
        match rx.recv_timeout(until.saturating_duration_since(Instant::now())) {
            Ok(result) => return result,
            Err(RecvTimeoutError::Timeout) => {}
            // The pool dropped the reply without sending: the render panicked past `catch_unwind`.
            Err(RecvTimeoutError::Disconnected) => return Err(panicked(template)),
        }
    }
}

/// Queue `template` on `pool` within `limits` and return a future for its result, which awaits
/// it within its limits without blocking the runtime. Dropping the future abandons the render
/// (a request whose client went away stops spending the pool).
///
/// The future needs a Tokio runtime with its timer enabled.
pub(crate) fn render_async(
    pool: &Pool,
    env: &Arc<Environment<'static>>,
    template: &str,
    ctx: Value,
    limits: &SandboxLimits,
) -> impl Future<Output = Result<String, ThemeError>> + Send + 'static {
    let wall_deadline = Instant::now() + limits.render_wall_time;
    let watch = Arc::new(RenderWatch::default());
    let (tx, mut rx) = oneshot::channel();
    let submitted = pool.submit(job(
        env,
        template,
        ctx,
        limits,
        wall_deadline,
        &watch,
        Reply::Async(tx),
    ));
    let template = template.to_owned();
    let limits = limits.clone();
    // Armed now, not at first poll, so a future dropped before it is ever polled still
    // abandons its queued render.
    let mut guard = AbandonOnDrop(Some(Arc::clone(&watch)));
    async move {
        if let Err(refused) = submitted {
            guard.disarm();
            return Err(refused);
        }
        loop {
            let until = match look(&watch, &limits, wall_deadline, &template) {
                Look::Wait(until) => until,
                Look::Over(error) => {
                    // A result that came in as the limit passed still counts.
                    return match rx.try_recv() {
                        Ok(result) => {
                            guard.disarm();
                            result
                        }
                        // The guard marks the render abandoned as it drops.
                        Err(oneshot::error::TryRecvError::Empty) => Err(error),
                        Err(oneshot::error::TryRecvError::Closed) => {
                            guard.disarm();
                            Err(panicked(&template))
                        }
                    };
                }
            };
            match tokio::time::timeout_at(tokio::time::Instant::from_std(until), &mut rx).await {
                Ok(Ok(result)) => {
                    guard.disarm();
                    return result;
                }
                Ok(Err(_)) => {
                    guard.disarm();
                    return Err(panicked(&template));
                }
                Err(_elapsed) => {}
            }
        }
    }
}

/// What the caller makes of a render it is waiting on, at one look.
enum Look {
    /// Within its limits: wait for its result until this instant, then look again.
    Wait(Instant),
    /// Past a limit: give up with this error.
    Over(ThemeError),
}

/// Look at the render `watch` follows: whether it has used its CPU-time budget, whether its
/// wall-clock deadline has passed, and if neither, when to look again.
fn look(
    watch: &RenderWatch,
    limits: &SandboxLimits,
    wall_deadline: Instant,
    template: &str,
) -> Look {
    let budget = limits.render_cpu_time;
    let used = watch.started.get().map(|start| start.used());
    if let Some(used) = used
        && used >= budget
    {
        return Look::Over(ThemeError::Timeout {
            template: template.to_owned(),
            limit: budget,
        });
    }
    let now = Instant::now();
    if now >= wall_deadline {
        return Look::Over(ThemeError::Stalled {
            template: template.to_owned(),
            limit: limits.render_wall_time,
            cpu_used: used,
        });
    }
    // CPU time advances no faster than the wall clock, so the render cannot run out of budget
    // before what it has left passes. Not started yet: look again a whole budget later.
    let left = used.map_or(budget, |used| budget - used);
    Look::Wait((now + left.max(MIN_LOOK_INTERVAL)).min(wall_deadline))
}

/// The error for a render whose reply was dropped unsent.
fn panicked(template: &str) -> ThemeError {
    ThemeError::WorkerPanicked {
        template: template.to_owned(),
    }
}

/// Marks a render abandoned when dropped while still armed: past a limit, or when the future
/// awaiting the render is dropped before it finishes.
struct AbandonOnDrop(Option<Arc<RenderWatch>>);

impl AbandonOnDrop {
    /// The render finished (or was never queued): dropping the guard no longer abandons it.
    fn disarm(&mut self) {
        self.0 = None;
    }
}

impl Drop for AbandonOnDrop {
    fn drop(&mut self) {
        if let Some(watch) = &self.0 {
            watch.abandoned.store(true, Ordering::Relaxed);
        }
    }
}

/// A pool job for one render.
fn job(
    env: &Arc<Environment<'static>>,
    template: &str,
    ctx: Value,
    limits: &SandboxLimits,
    wall_deadline: Instant,
    watch: &Arc<RenderWatch>,
    reply: Reply,
) -> Job {
    Job {
        env: Arc::clone(env),
        template: template.to_owned(),
        ctx,
        max_output_bytes: limits.max_output_bytes,
        watch: Arc::clone(watch),
        wall_deadline,
        wall_limit: limits.render_wall_time,
        reply,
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
