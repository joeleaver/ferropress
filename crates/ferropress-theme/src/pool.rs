//! The render pool: a fixed set of dedicated threads that run every theme render, fed by a
//! bounded queue.
//!
//! Renders never run on the caller's thread. An async caller ([`ThemeEngine::render_async`])
//! awaits the result with the render's deadline, so a slow or refused render never holds an
//! async runtime worker; a blocking caller ([`ThemeEngine::render`]) waits on a channel with
//! the same deadline. The deadline counts from submission, so time spent queued is part of the
//! render's [`SandboxLimits::render_timeout`].
//!
//! The pool bounds what a burst of slow renders can cost: at most one thread per core runs
//! renders (each bounded by fuel), at most [`QUEUE_PER_THREAD`] renders per thread wait, and a
//! render whose deadline passed while it waited is dropped without running. A panic inside a
//! render is caught, so it fails that render and never takes a pool thread down.
//!
//! [`ThemeEngine::render`]: crate::ThemeEngine::render
//! [`ThemeEngine::render_async`]: crate::ThemeEngine::render_async

use std::collections::VecDeque;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock, PoisonError, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use minijinja::{Environment, Value};
use tokio::sync::oneshot;

use crate::ThemeError;
use crate::budget::render_on_worker;

/// Stack for a render thread. MiniJinja recurses through includes and macros up to
/// [`SandboxLimits::recursion_limit`](crate::SandboxLimits::recursion_limit) deep; this
/// matches a main thread's usual 8 MiB rather than a spawned thread's 2 MiB, so the recursion
/// limit trips before the stack does.
const WORKER_STACK_BYTES: usize = 8 * 1024 * 1024;

/// How many renders may wait per pool thread before a new one is refused with
/// [`ThemeError::Overloaded`]. A queued render holds its serialized context; this keeps the
/// queue's memory bounded under a flood while leaving far more room than a pool can work
/// through within one render's time budget.
pub(crate) const QUEUE_PER_THREAD: usize = 64;

/// The fewest and most render threads, whatever the machine reports.
const MIN_THREADS: usize = 2;
const MAX_THREADS: usize = 32;

/// Where a render's result goes.
pub(crate) enum Reply {
    /// A blocking caller waiting on a channel (capacity 1, so the send never blocks).
    Blocking(mpsc::SyncSender<Result<String, ThemeError>>),
    /// An async caller awaiting a oneshot.
    Async(oneshot::Sender<Result<String, ThemeError>>),
}

impl Reply {
    /// Deliver `result`. The caller may already have given up (a timeout, or a dropped
    /// future); a failed send is expected then.
    fn send(self, result: Result<String, ThemeError>) {
        match self {
            Self::Blocking(tx) => {
                let _ = tx.send(result);
            }
            Self::Async(tx) => {
                let _ = tx.send(result);
            }
        }
    }
}

/// One render waiting for a pool thread.
pub(crate) struct Job {
    pub(crate) env: Arc<Environment<'static>>,
    pub(crate) template: String,
    pub(crate) ctx: Value,
    pub(crate) max_output_bytes: usize,
    /// Set by the caller when it stops waiting; the render then stops at its next write, or
    /// is dropped unrun if it has not started.
    pub(crate) abandoned: Arc<AtomicBool>,
    /// When the caller stops waiting.
    pub(crate) deadline: Instant,
    /// The time budget `deadline` was computed from, for the error.
    pub(crate) limit: Duration,
    pub(crate) reply: Reply,
}

/// A render pool: its queue and the threads that drain it. The process uses one, started on
/// first use ([`submit`]); tests build small ones of their own.
pub(crate) struct Pool {
    queue: Mutex<VecDeque<Job>>,
    ready: Condvar,
    capacity: usize,
}

impl Pool {
    /// Start a pool of `threads` threads whose queue holds at most `capacity` waiting jobs.
    /// The pool lives for the rest of the process. `Err` when not one thread could start.
    pub(crate) fn start(threads: usize, capacity: usize) -> Result<&'static Pool, String> {
        let pool: &'static Pool = Box::leak(Box::new(Pool {
            queue: Mutex::new(VecDeque::new()),
            ready: Condvar::new(),
            capacity,
        }));
        let mut started = 0;
        let mut last_error = None;
        for i in 0..threads {
            match thread::Builder::new()
                .name(format!("fp-theme-render-{i}"))
                .stack_size(WORKER_STACK_BYTES)
                .spawn(move || pool.work())
            {
                Ok(_) => started += 1,
                Err(e) => last_error = Some(e),
            }
        }
        match (started, last_error) {
            (0, Some(e)) => Err(format!("starting theme render threads: {e}")),
            _ => Ok(pool),
        }
    }

    /// Queue `job` for a pool thread, or refuse it when the queue is full.
    pub(crate) fn submit(&self, job: Job) -> Result<(), ThemeError> {
        let mut queue = self.queue.lock().unwrap_or_else(PoisonError::into_inner);
        if queue.len() >= self.capacity {
            return Err(ThemeError::Overloaded {
                template: job.template,
                capacity: self.capacity,
            });
        }
        queue.push_back(job);
        drop(queue);
        self.ready.notify_one();
        Ok(())
    }

    /// A pool thread: take jobs forever.
    fn work(&self) {
        loop {
            let job = {
                let mut queue = self.queue.lock().unwrap_or_else(PoisonError::into_inner);
                loop {
                    match queue.pop_front() {
                        Some(job) => break job,
                        None => {
                            queue = self
                                .ready
                                .wait(queue)
                                .unwrap_or_else(PoisonError::into_inner);
                        }
                    }
                }
            };
            run(job);
        }
    }
}

/// Queue `job` on the process-wide pool, starting it on first use with one thread per core
/// (within [`MIN_THREADS`]..=[`MAX_THREADS`]) and [`QUEUE_PER_THREAD`] waiting jobs per thread.
/// A start that fails (not one thread could be spawned) is not remembered: that render fails
/// with [`ThemeError::Worker`] and the next one tries again.
pub(crate) fn submit(job: Job) -> Result<(), ThemeError> {
    static POOL: OnceLock<&'static Pool> = OnceLock::new();
    static STARTING: Mutex<()> = Mutex::new(());
    let pool = match POOL.get() {
        Some(pool) => pool,
        None => {
            let _starting = STARTING.lock().unwrap_or_else(PoisonError::into_inner);
            match POOL.get() {
                Some(pool) => pool,
                None => {
                    let threads = thread::available_parallelism()
                        .map_or(MIN_THREADS, usize::from)
                        .clamp(MIN_THREADS, MAX_THREADS);
                    let pool = Pool::start(threads, threads * QUEUE_PER_THREAD)
                        .map_err(|e| ThemeError::Worker(std::io::Error::other(e)))?;
                    POOL.get_or_init(|| pool)
                }
            }
        }
    };
    pool.submit(job)
}

/// Run one job, unless its caller has already given up on it.
fn run(job: Job) {
    let Job {
        env,
        template,
        ctx,
        max_output_bytes,
        abandoned,
        deadline,
        limit,
        reply,
    } = job;
    if abandoned.load(Ordering::Relaxed) || Instant::now() >= deadline {
        // Its caller timed out (or is about to); don't spend the pool on it. Say so, rather
        // than dropping the reply, which a blocking caller would read as a panic.
        reply.send(Err(ThemeError::Timeout { template, limit }));
        return;
    }
    let result = catch_unwind(AssertUnwindSafe(|| {
        render_on_worker(&env, &template, ctx, max_output_bytes, &abandoned)
    }))
    .unwrap_or_else(|_| Err(ThemeError::WorkerPanicked { template }));
    reply.send(result);
}
