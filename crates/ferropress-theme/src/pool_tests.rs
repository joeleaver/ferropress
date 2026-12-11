//! Tests for the render pool and the async render path: awaiting never blocks the runtime, a
//! dropped future abandons its render, panics are contained, a full queue refuses, and a job
//! whose wall-clock deadline passed while queued never runs.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use minijinja::{Environment, Value};

use super::*;
use crate::pool::{Job, Pool, RenderWatch, Reply};

#[derive(Serialize)]
struct Empty {}

/// Nested loops that write on every step: they run for minutes unless stopped, and a stop
/// takes effect at the next write.
pub(crate) const RUNAWAY: &str =
    "{% for i in range(100000) %}{% for j in range(100000) %}{{ tick() }}.{% endfor %}{% endfor %}";

/// An engine holding `RUNAWAY` as `t` (and `{{ x }}` as `ok`), with fuel and output unbounded
/// and `tick()` counting calls into the returned counter.
fn runaway_engine(timeout: Duration) -> (ThemeEngine, Arc<AtomicUsize>) {
    let ticks = Arc::new(AtomicUsize::new(0));
    let mut engine = ThemeEngine::new(SandboxLimits {
        fuel: u64::MAX,
        render_cpu_time: timeout,
        render_wall_time: Duration::from_secs(60),
        max_output_bytes: usize::MAX,
        ..SandboxLimits::default()
    });
    engine
        .add_template("t".to_owned(), RUNAWAY.to_owned())
        .expect("add_template");
    engine
        .add_template("ok".to_owned(), "{{ x }}".to_owned())
        .expect("add_template");
    let counter = Arc::clone(&ticks);
    Arc::make_mut(&mut engine.env).add_function("tick", move || {
        counter.fetch_add(1, Ordering::Relaxed);
        String::new()
    });
    (engine, ticks)
}

/// Whether `ticks` stays still for a while after giving a stop time to land.
fn stops_ticking(ticks: &AtomicUsize) -> bool {
    thread::sleep(Duration::from_millis(100));
    let settled = ticks.load(Ordering::Relaxed);
    thread::sleep(Duration::from_millis(200));
    ticks.load(Ordering::Relaxed) == settled
}

#[derive(Serialize)]
struct X {
    x: &'static str,
}

#[tokio::test]
async fn render_async_renders_like_render() {
    let (engine, _) = runaway_engine(Duration::from_secs(5));
    let ctx = X { x: "<b>" };
    let awaited = engine.render_async("ok", &ctx).await.expect("render");
    assert_eq!(awaited, "&lt;b&gt;");
    assert_eq!(awaited, engine.render("ok", &ctx).expect("render"));
    assert!(matches!(
        engine.render_async("missing", &ctx).await,
        Err(ThemeError::Template(_))
    ));
}

/// On a single-threaded runtime, a task keeps running while another awaits a render that runs
/// past its budget: the wait never blocks the runtime's only thread. The render then fails
/// with `Timeout`, and its render stops.
#[tokio::test(flavor = "current_thread")]
async fn awaiting_a_slow_render_never_blocks_the_runtime() {
    let budget = Duration::from_millis(200);
    let (engine, ticks) = runaway_engine(budget);
    let beats = Arc::new(AtomicUsize::new(0));
    let heartbeat = {
        let beats = Arc::clone(&beats);
        tokio::spawn(async move {
            loop {
                beats.fetch_add(1, Ordering::Relaxed);
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
    };
    let started = Instant::now();
    let result = engine.render_async("t", &Empty {}).await;
    let waited = started.elapsed();
    heartbeat.abort();
    match result {
        Err(ThemeError::Timeout { limit, .. }) => assert_eq!(limit, budget),
        other => panic!("expected Timeout, got {other:?}"),
    }
    // CPU time advances slower than wall time when the machine is oversubscribed (tests run in
    // parallel), so allow far more than the budget; the runaway would run for minutes.
    assert!(waited < Duration::from_secs(5), "waited {waited:?}");
    let beats = beats.load(Ordering::Relaxed);
    assert!(
        beats >= 10,
        "the runtime ran only {beats} heartbeats during the render"
    );
    assert!(stops_ticking(&ticks), "the timed-out render kept running");
}

/// Dropping the future (a client that went away) abandons the render: it stops at its next
/// write, long before its own deadline.
#[tokio::test]
async fn dropping_the_future_abandons_the_render() {
    let (engine, ticks) = runaway_engine(Duration::from_secs(30));
    let rendering = engine.render_async("t", &Empty {});
    assert!(
        tokio::time::timeout(Duration::from_millis(50), rendering)
            .await
            .is_err(),
        "the render cannot finish in 50 ms"
    );
    assert!(ticks.load(Ordering::Relaxed) > 0, "the render had started");
    assert!(stops_ticking(&ticks), "the abandoned render kept running");
}

/// `renders_awaited` counts a render from the call until its caller stops waiting: while a
/// future is pending, once it resolves, and when it is dropped mid-render; and while a blocking
/// caller waits.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn renders_awaited_counts_callers_still_waiting() {
    let (engine, ticks) = runaway_engine(Duration::from_secs(30));
    let engine = Arc::new(engine);
    assert_eq!(engine.render_async("ok", &X { x: "a" }).await.unwrap(), "a");
    assert_eq!(
        engine.renders_awaited(),
        0,
        "a finished render no longer counts"
    );

    let first = engine.render_async("t", &Empty {});
    let second = engine.render_async("t", &Empty {});
    assert_eq!(
        engine.renders_awaited(),
        2,
        "counted from the call, before any poll"
    );
    drop(first);
    assert_eq!(
        engine.renders_awaited(),
        1,
        "a dropped future no longer counts"
    );
    drop(second);
    assert_eq!(engine.renders_awaited(), 0);

    assert!(stops_ticking(&ticks), "the dropped renders stopped");

    // A blocking caller, on an engine whose renders time out soon.
    let (engine, ticks) = runaway_engine(Duration::from_secs(2));
    let engine = Arc::new(engine);
    let blocking = {
        let engine = Arc::clone(&engine);
        thread::spawn(move || engine.render("t", &Empty {}))
    };
    while ticks.load(Ordering::Relaxed) == 0 {
        thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(
        engine.renders_awaited(),
        1,
        "a blocking caller counts while it waits"
    );
    assert!(matches!(
        blocking.join().expect("blocking caller"),
        Err(ThemeError::Timeout { .. })
    ));
    assert_eq!(
        engine.renders_awaited(),
        0,
        "a caller that returned no longer counts"
    );
}

/// A future dropped before it is ever polled abandons its queued render too.
#[test]
fn a_future_dropped_unpolled_abandons_its_render() {
    let (engine, ticks) = runaway_engine(Duration::from_secs(30));
    drop(engine.render_async("t", &Empty {}));
    assert!(stops_ticking(&ticks), "the abandoned render kept running");
}

/// A panic inside a render fails that render with `WorkerPanicked`, and the pool's threads
/// survive it: after more panics than the pool has threads, a render still succeeds.
#[test]
fn a_panicking_render_fails_alone_and_the_pool_survives() {
    let mut engine = ThemeEngine::new(SandboxLimits::default());
    engine
        .add_template("boom".to_owned(), "{{ boom() }}".to_owned())
        .expect("add_template");
    engine
        .add_template("ok".to_owned(), "fine".to_owned())
        .expect("add_template");
    Arc::make_mut(&mut engine.env).add_function("boom", || -> String {
        panic!("a template function panicked")
    });
    for _ in 0..40 {
        assert!(matches!(
            engine.render("boom", &Empty {}),
            Err(ThemeError::WorkerPanicked { .. })
        ));
    }
    assert_eq!(engine.render("ok", &Empty {}).expect("render"), "fine");
}

/// A job for `env`'s template `t`, replying on a blocking channel.
pub(crate) fn job(
    env: &Arc<Environment<'static>>,
    wall_deadline: Instant,
    watch: &Arc<RenderWatch>,
) -> (Job, mpsc::Receiver<std::result::Result<String, ThemeError>>) {
    let (tx, rx) = mpsc::sync_channel(1);
    let job = Job {
        env: Arc::clone(env),
        template: "t".to_owned(),
        ctx: Value::from(()),
        max_output_bytes: usize::MAX,
        watch: Arc::clone(watch),
        wall_deadline,
        wall_limit: Duration::from_secs(1),
        reply: Reply::Blocking(tx),
    };
    (job, rx)
}

/// An environment whose `t` is `source`, with fuel unbounded and `tick()` counting.
pub(crate) fn env_with(source: &str, ticks: &Arc<AtomicUsize>) -> Arc<Environment<'static>> {
    let mut env = crate::sandbox::sandboxed_environment(&SandboxLimits {
        fuel: u64::MAX,
        ..SandboxLimits::default()
    });
    env.add_template_owned("t".to_owned(), source.to_owned())
        .expect("add_template");
    let counter = Arc::clone(ticks);
    env.add_function("tick", move || {
        counter.fetch_add(1, Ordering::Relaxed);
        String::new()
    });
    Arc::new(env)
}

/// With its thread busy and its queue full, a pool refuses the next render with `Overloaded`
/// instead of queueing without bound.
#[test]
fn a_full_queue_refuses_with_overloaded() {
    let ticks = Arc::new(AtomicUsize::new(0));
    let env = env_with(RUNAWAY, &ticks);
    let pool = Pool::start(1, 1).expect("pool starts");
    let stop = Arc::new(RenderWatch::default());
    let far = Instant::now() + Duration::from_secs(60);
    let (running, _r1) = job(&env, far, &stop);
    pool.submit(running).expect("the first job runs");
    // Wait until the thread has taken it, so the queue is empty again.
    while ticks.load(Ordering::Relaxed) == 0 {
        thread::sleep(Duration::from_millis(1));
    }
    let (queued, _r2) = job(&env, far, &stop);
    pool.submit(queued).expect("one job may wait");
    let (refused, _r3) = job(&env, far, &stop);
    match pool.submit(refused) {
        Err(ThemeError::Overloaded { capacity, .. }) => assert_eq!(capacity, 1),
        other => panic!("expected Overloaded, got {other:?}"),
    }
    stop.abandoned.store(true, Ordering::Relaxed);
}

/// A job whose wall-clock deadline passed while it waited is answered with `Stalled` (it never
/// started, so it used no CPU) and never runs.
#[test]
fn a_job_past_its_deadline_is_skipped() {
    let busy_ticks = Arc::new(AtomicUsize::new(0));
    let busy = env_with(RUNAWAY, &busy_ticks);
    let late_ticks = Arc::new(AtomicUsize::new(0));
    let late = env_with("{{ tick() }}", &late_ticks);
    let pool = Pool::start(1, 4).expect("pool starts");
    let stop = Arc::new(RenderWatch::default());
    let (blocker, _r1) = job(&busy, Instant::now() + Duration::from_secs(60), &stop);
    pool.submit(blocker).expect("submit");
    let never = Arc::new(RenderWatch::default());
    let (expired, rx) = job(&late, Instant::now() + Duration::from_millis(20), &never);
    pool.submit(expired).expect("submit");
    // Let its deadline pass while the blocker holds the only thread, then free the thread.
    thread::sleep(Duration::from_millis(50));
    stop.abandoned.store(true, Ordering::Relaxed);
    match rx.recv_timeout(Duration::from_secs(10)) {
        Ok(Err(ThemeError::Stalled { cpu_used: None, .. })) => {}
        other => panic!("expected the skipped job's Stalled, got {other:?}"),
    }
    assert_eq!(late_ticks.load(Ordering::Relaxed), 0, "the expired job ran");
}
