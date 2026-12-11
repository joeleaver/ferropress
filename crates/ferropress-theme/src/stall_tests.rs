//! Tests for what the CPU-time budget does not count, and for the wall-clock limit behind it: a
//! render that waits in the queue or whose thread is stalled (here, asleep: time passing
//! without the thread on CPU) is not failed for it, while one that burns CPU still is; and a
//! render held up past the wall-clock limit fails with `Stalled`, the host's fault.

use std::sync::Arc;
use std::sync::atomic::AtomicUsize;
use std::time::{Duration, Instant};

use minijinja::{Environment, Value};

use super::*;
use crate::pool::{Pool, RenderWatch};
use crate::pool_tests::{env_with, job};

#[derive(Serialize)]
struct Empty {}

/// Limits with fuel and output unbounded, a CPU-time budget of `cpu` and a wall-clock limit of
/// `wall`.
fn limits(cpu: Duration, wall: Duration) -> SandboxLimits {
    SandboxLimits {
        fuel: u64::MAX,
        render_cpu_time: cpu,
        render_wall_time: wall,
        max_output_bytes: usize::MAX,
        ..SandboxLimits::default()
    }
}

/// Install `nap(ms)`, which sleeps the render thread: wall-clock time passes, CPU time doesn't,
/// as when the host deschedules the thread or pauses the VM.
fn add_nap(env: &mut Environment<'static>) {
    env.add_function("nap", |ms: u64| {
        std::thread::sleep(Duration::from_millis(ms));
        String::new()
    });
}

/// An engine holding one template `t` with `source` (which may call `nap`), under `limits`.
fn engine_with(limits: SandboxLimits, source: &str) -> ThemeEngine {
    let mut engine = ThemeEngine::new(limits);
    engine
        .add_template("t".to_owned(), source.to_owned())
        .expect("add_template");
    add_nap(Arc::make_mut(&mut engine.env));
    engine
}

/// A sandboxed environment whose `t` is `source`, with `nap` installed.
fn napping_env(source: &str, limits: &SandboxLimits) -> Arc<Environment<'static>> {
    let mut env = crate::sandbox::sandboxed_environment(limits);
    env.add_template_owned("t".to_owned(), source.to_owned())
        .expect("add_template");
    add_nap(&mut env);
    Arc::new(env)
}

/// A one-thread pool whose thread is busy sleeping for `busy` (a render that does not count
/// against anyone else's CPU budget, but holds the thread), so the next render queues.
fn pool_busy_for(busy: Duration) -> &'static Pool {
    let pool = Pool::start(1, 4).expect("pool starts");
    let env = napping_env(
        &format!("{{{{ nap({}) }}}}", busy.as_millis()),
        &SandboxLimits::default(),
    );
    let started = Arc::new(RenderWatch::default());
    let (blocker, _reply) = job(&env, Instant::now() + Duration::from_secs(60), &started);
    pool.submit(blocker).expect("submit");
    // Wait until the thread has taken it, so the next job queues behind it.
    while started.started.get().is_none() {
        std::thread::sleep(Duration::from_millis(1));
    }
    pool
}

/// A render whose thread sleeps for three times its CPU budget still renders: the budget counts
/// the thread's CPU time, not the time that passed.
#[cfg(any(target_os = "linux", target_os = "android"))]
#[test]
fn a_stalled_render_is_not_charged_for_the_stall() {
    let engine = engine_with(
        limits(Duration::from_millis(100), Duration::from_secs(10)),
        "{{ nap(300) }}ok",
    );
    let started = Instant::now();
    assert_eq!(engine.render("t", &Empty {}).expect("renders"), "ok");
    assert!(started.elapsed() >= Duration::from_millis(300));
}

/// The same through the async path the server uses.
#[cfg(any(target_os = "linux", target_os = "android"))]
#[tokio::test(flavor = "current_thread")]
async fn a_stalled_async_render_is_not_charged_for_the_stall() {
    let engine = engine_with(
        limits(Duration::from_millis(100), Duration::from_secs(10)),
        "{{ nap(300) }}ok",
    );
    assert_eq!(
        engine.render_async("t", &Empty {}).await.expect("renders"),
        "ok"
    );
}

/// A render that waits in the queue for three times its CPU budget still renders: the budget
/// counts from when it starts running, not from when it was queued.
#[test]
fn a_queued_render_is_not_charged_for_the_wait() {
    let ok_limits = limits(Duration::from_millis(100), Duration::from_secs(10));
    let pool = pool_busy_for(Duration::from_millis(300));
    let ticks = Arc::new(AtomicUsize::new(0));
    let env = env_with("{{ tick() }}ok", &ticks);
    let started = Instant::now();
    let rendered = budget::render_blocking(pool, &env, "t", Value::from(()), &ok_limits);
    assert_eq!(rendered.expect("renders"), "ok");
    assert!(
        started.elapsed() >= Duration::from_millis(250),
        "the render did wait behind the busy thread ({:?})",
        started.elapsed()
    );
}

/// A render that stalls and then burns CPU still fails with `Timeout`: the stall is not
/// counted, the burning is. The caller waits out the stall and then about one budget.
#[test]
#[cfg(any(target_os = "linux", target_os = "android"))]
fn a_render_that_stalls_then_burns_cpu_times_out() {
    let budget = Duration::from_millis(100);
    let engine = engine_with(
        limits(budget, Duration::from_secs(60)),
        "{{ nap(300) }}{% for i in range(100000) %}{% for j in range(100000) %}.{% endfor %}{% endfor %}",
    );
    let started = Instant::now();
    let err = engine.render("t", &Empty {}).expect_err("runaway");
    let waited = started.elapsed();
    match &err {
        ThemeError::Timeout { limit, .. } => assert_eq!(*limit, budget),
        other => panic!("expected Timeout, got {other:?}"),
    }
    assert!(err.is_template_fault());
    assert!(
        waited >= Duration::from_millis(300) + budget,
        "the stall was not charged: {waited:?}"
    );
    assert!(
        waited < Duration::from_secs(10),
        "the caller was back soon after the budget ran out: {waited:?}"
    );
}

/// A render whose thread stalls past the wall-clock limit, with CPU budget to spare, fails with
/// `Stalled`: promptly, saying how little CPU it used, and as the host's fault (so a live
/// theme's fallback revision is not served for it).
#[test]
fn a_render_stalled_past_the_wall_limit_fails_as_the_hosts_fault() {
    let wall = Duration::from_millis(100);
    let limits = limits(Duration::from_secs(10), wall);
    // A pool of its own, so other tests' renders cannot keep this one queued past the limit.
    let pool = Pool::start(1, 4).expect("pool starts");
    let env = napping_env("{{ nap(1000) }}ok", &limits);
    let started = Instant::now();
    let err =
        budget::render_blocking(pool, &env, "t", Value::from(()), &limits).expect_err("stalls");
    let waited = started.elapsed();
    match &err {
        ThemeError::Stalled {
            template,
            limit,
            cpu_used: Some(used),
        } => {
            assert_eq!(template, "t");
            assert_eq!(*limit, wall);
            assert!(*used < wall, "a sleeping render used {used:?}");
        }
        other => panic!("expected Stalled after starting, got {other:?}"),
    }
    assert!(waited < Duration::from_millis(900), "waited {waited:?}");
    assert!(!err.is_template_fault(), "a stall is not the template's");
    assert!(err.is_budget());
    let message = err.to_string();
    assert!(
        message.contains("100 ms wall-clock limit")
            && message.contains("not a fault of the template"),
        "{message}"
    );
}

/// The same for the async path, which the server uses.
#[tokio::test(flavor = "current_thread")]
async fn an_async_render_stalled_past_the_wall_limit_fails_as_the_hosts_fault() {
    let limits = limits(Duration::from_secs(10), Duration::from_millis(100));
    // A pool of its own, so other tests' renders cannot keep this one queued past the limit.
    let pool = Pool::start(1, 4).expect("pool starts");
    let env = napping_env("{{ nap(1000) }}ok", &limits);
    match budget::render_async(pool, &env, "t", Value::from(()), &limits).await {
        Err(ThemeError::Stalled {
            cpu_used: Some(_), ..
        }) => {}
        other => panic!("expected Stalled after starting, got {other:?}"),
    }
}

/// A render still queued when the wall-clock limit passes fails with `Stalled`, saying it never
/// started, and never runs.
#[test]
fn a_render_queued_past_the_wall_limit_fails_unstarted() {
    let pool = pool_busy_for(Duration::from_millis(500));
    let ticks = Arc::new(AtomicUsize::new(0));
    let env = env_with("{{ tick() }}ok", &ticks);
    let rendered = budget::render_blocking(
        pool,
        &env,
        "t",
        Value::from(()),
        &limits(Duration::from_secs(10), Duration::from_millis(100)),
    );
    match rendered {
        Err(ref err @ ThemeError::Stalled { cpu_used: None, .. }) => {
            assert!(err.to_string().contains("render queue"), "{err}");
        }
        other => panic!("expected Stalled before starting, got {other:?}"),
    }
    // Once the busy thread frees up, the abandoned render is dropped unrun.
    std::thread::sleep(Duration::from_millis(600));
    assert_eq!(ticks.load(std::sync::atomic::Ordering::Relaxed), 0);
}
