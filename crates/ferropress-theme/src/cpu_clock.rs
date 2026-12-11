//! How much of the render budget a running render has used: the CPU time of the pool thread
//! running it, counted from when the render started on that thread.
//!
//! CPU time, not wall-clock time, so that what the host does to the thread (a paused or
//! migrated VM, stolen vCPU time, other threads busy on every core) does not count against the
//! template. Time a render waits in the pool's queue never counts either: the budget starts
//! when the render does.
//!
//! The caller reads the clock while the render runs on another thread. On Linux and Android
//! that is the kernel's CPU clock for the render thread, read with `clock_gettime` from any
//! thread. On other platforms there is no such clock here, and a render's use is its wall-clock
//! time since it started: still excluding queue time, but counting stalls. That is the
//! conservative side (a stall can only fail a render early, never let a runaway one run on).

use std::time::{Duration, Instant};

/// When a render started on its pool thread, from which [`used`](Self::used) measures it.
/// Made on the render thread; read from any thread.
#[derive(Debug)]
pub(crate) struct RenderStart {
    wall: Instant,
    cpu: Option<(ThreadCpuClock, Duration)>,
}

impl RenderStart {
    /// The render on the calling thread starts now.
    pub(crate) fn now() -> Self {
        let clock = ThreadCpuClock::current();
        let cpu = clock.and_then(|clock| clock.read().map(|at| (clock, at)));
        Self {
            wall: Instant::now(),
            cpu,
        }
    }

    /// How much of its budget the render has used since it started: its thread's CPU time,
    /// or, where that clock cannot be read, the wall-clock time since it started.
    pub(crate) fn used(&self) -> Duration {
        self.cpu
            .and_then(|(clock, at)| clock.read().map(|now| now.saturating_sub(at)))
            .unwrap_or_else(|| self.wall.elapsed())
    }
}

/// The CPU-time clock of one thread, readable from any thread.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ThreadCpuClock(
    #[cfg(any(target_os = "linux", target_os = "android"))] nix::time::ClockId,
);

#[cfg(any(target_os = "linux", target_os = "android"))]
impl ThreadCpuClock {
    /// The calling thread's CPU clock, as an id another thread can read.
    ///
    /// `CLOCK_THREAD_CPUTIME_ID` names "the calling thread" to whoever reads it, so it cannot
    /// be handed to another thread. The kernel's id for one thread's clock is what glibc's
    /// `pthread_getcpuclockid` returns and the kernel's `posix-timers` ABI defines: the
    /// thread id, complemented and shifted left by 3, with the per-thread bit (4) and the
    /// `CPUCLOCK_SCHED` clock (2, the scheduler's nanosecond count of time on CPU). It is
    /// computed here because the workspace forbids the `unsafe` a direct libc call would need;
    /// the test `the_shared_id_reads_the_threads_own_clock` checks it against
    /// `CLOCK_THREAD_CPUTIME_ID`.
    pub(crate) fn current() -> Option<Self> {
        const CPUCLOCK_PERTHREAD: nix::libc::clockid_t = 4;
        const CPUCLOCK_SCHED: nix::libc::clockid_t = 2;
        let tid: nix::libc::clockid_t = nix::unistd::gettid().as_raw();
        let id = ((!tid) << 3) | CPUCLOCK_PERTHREAD | CPUCLOCK_SCHED;
        Some(Self(nix::time::ClockId::from_raw(id)))
    }

    /// The CPU time the thread has used so far; `None` if the clock cannot be read (the thread
    /// has exited, which a pool thread never does).
    pub(crate) fn read(self) -> Option<Duration> {
        nix::time::clock_gettime(self.0).ok().map(Duration::from)
    }
}

#[cfg(not(any(target_os = "linux", target_os = "android")))]
impl ThreadCpuClock {
    /// No thread CPU clock readable from another thread on this platform.
    pub(crate) fn current() -> Option<Self> {
        None
    }

    /// Never called: [`current`](Self::current) makes no clock.
    pub(crate) fn read(self) -> Option<Duration> {
        None
    }
}

#[cfg(all(test, any(target_os = "linux", target_os = "android")))]
mod tests {
    use std::sync::mpsc;
    use std::thread;
    use std::time::Duration;

    use super::*;

    /// The calling thread's CPU time, from `CLOCK_THREAD_CPUTIME_ID`.
    fn own_cpu_time() -> Duration {
        Duration::from(
            nix::time::clock_gettime(nix::time::ClockId::CLOCK_THREAD_CPUTIME_ID)
                .expect("own clock"),
        )
    }

    /// Spin on the calling thread until it has used `cpu` more CPU time (however long that
    /// takes on a loaded machine).
    fn burn(cpu: Duration) {
        let until = own_cpu_time() + cpu;
        let mut x = 0u64;
        while own_cpu_time() < until {
            x = std::hint::black_box(x.wrapping_add(1));
        }
    }

    /// The id handed to other threads is the thread's own CPU clock: read on the thread
    /// itself, it agrees with `CLOCK_THREAD_CPUTIME_ID`.
    #[test]
    fn the_shared_id_reads_the_threads_own_clock() {
        burn(Duration::from_millis(20));
        let clock = ThreadCpuClock::current().expect("a clock on Linux");
        let before = own_cpu_time();
        let shared = clock.read().expect("the shared id reads");
        let after = own_cpu_time();
        assert!(
            before <= shared && shared <= after,
            "{before:?} <= {shared:?} <= {after:?}"
        );
        assert!(shared >= Duration::from_millis(20), "{shared:?}");
    }

    /// Read from another thread, the clock counts the time its thread spends on CPU and not
    /// the time it sleeps.
    #[test]
    fn another_thread_sees_cpu_time_and_not_sleep() {
        let (tx, rx) = mpsc::channel();
        let (done_tx, done) = mpsc::channel::<()>();
        let (go, wait) = mpsc::channel::<()>();
        let worker = thread::spawn(move || {
            tx.send(RenderStart::now()).expect("send");
            thread::sleep(Duration::from_millis(200));
            done_tx.send(()).expect("slept");
            burn(Duration::from_millis(100));
            done_tx.send(()).expect("burned");
            // Stay alive while the main thread reads the clock.
            wait.recv().expect("go");
        });
        let start = rx.recv().expect("start");
        assert!(start.cpu.is_some(), "the clock reads on Linux");
        done.recv().expect("slept");
        let slept = start.used();
        assert!(
            slept < Duration::from_millis(50),
            "200 ms asleep counted {slept:?}"
        );
        done.recv().expect("burned");
        let burned = start.used();
        assert!(
            burned >= Duration::from_millis(100),
            "100 ms of CPU counted {burned:?}"
        );
        go.send(()).expect("go");
        worker.join().expect("worker");
    }
}
