//! The out-of-engine half of the theme sandbox: each render runs on its own worker thread, so
//! the caller can stop waiting when [`SandboxLimits::render_timeout`] passes, and writes into a
//! [`BudgetWriter`] that enforces the output cap as bytes arrive and stops the render once the
//! caller has given up on it.
//!
//! A thread cannot be killed, so a timed-out worker is told to stop rather than stopped: the
//! writer refuses its next write to the page, and the fuel budget bounds how long it can run without
//! writing. Neither leaves the caller waiting past its budget.

use std::io;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;

use minijinja::{Environment, ErrorKind, Value};

use crate::{SandboxLimits, ThemeError};

/// Stack for a render worker. MiniJinja recurses through includes and macros up to
/// [`SandboxLimits::recursion_limit`] deep; this matches a main thread's usual 8 MiB rather
/// than a spawned thread's 2 MiB, so the recursion limit trips before the stack does.
const WORKER_STACK_BYTES: usize = 8 * 1024 * 1024;

/// Render `template` from `env` with `ctx` on a worker thread, within `limits`.
pub(crate) fn render_within_budget(
    env: &Arc<Environment<'static>>,
    template: &str,
    ctx: Value,
    limits: &SandboxLimits,
) -> Result<String, ThemeError> {
    let abandoned = Arc::new(AtomicBool::new(false));
    // Capacity 1: the worker's single send never blocks, even when nobody receives it.
    let (tx, rx) = mpsc::sync_channel(1);
    {
        let env = Arc::clone(env);
        let name = template.to_owned();
        let max_output_bytes = limits.max_output_bytes;
        let abandoned = Arc::clone(&abandoned);
        thread::Builder::new()
            .name("fp-theme-render".to_owned())
            .stack_size(WORKER_STACK_BYTES)
            .spawn(move || {
                let result = render_on_worker(&env, &name, ctx, max_output_bytes, &abandoned);
                // The caller is gone after a timeout; a failed send is expected then.
                let _ = tx.send(result);
            })
            .map_err(ThemeError::Worker)?;
    }
    match rx.recv_timeout(limits.render_timeout) {
        Ok(result) => result,
        Err(RecvTimeoutError::Timeout) => {
            abandoned.store(true, Ordering::Relaxed);
            Err(ThemeError::Timeout {
                template: template.to_owned(),
                limit: limits.render_timeout,
            })
        }
        // The worker dropped its sender without sending: it panicked.
        Err(RecvTimeoutError::Disconnected) => Err(ThemeError::WorkerPanicked {
            template: template.to_owned(),
        }),
    }
}

/// The worker's half: render into a [`BudgetWriter`] and turn the outcome into a typed result.
fn render_on_worker(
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
