//! Tests for the render budget: the CPU-time budget against renders that burn CPU, fuel, the
//! output cap and the function/filter/test allow-list. What the CPU budget does not count
//! (queueing, a stalled thread) and the wall-clock limit are in `stall_tests`.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use super::*;

#[derive(Serialize)]
struct Empty {}

/// An engine holding one template `t` with `source`, under `limits`.
fn engine_with(limits: SandboxLimits, source: &str) -> ThemeEngine {
    let mut engine = ThemeEngine::new(limits);
    engine
        .add_template("t".to_owned(), source.to_owned())
        .expect("add_template");
    engine
}

/// Limits with fuel and output effectively unbounded and a wall-clock limit far off, so only
/// the CPU-time budget can stop a render.
fn clock_only(timeout: Duration) -> SandboxLimits {
    SandboxLimits {
        fuel: u64::MAX,
        render_cpu_time: timeout,
        render_wall_time: Duration::from_secs(60),
        max_output_bytes: usize::MAX,
        ..SandboxLimits::default()
    }
}

/// The design's own case (section 9): nested `range` loops would run for minutes. The render
/// fails with `Timeout` once it has burned its CPU-time budget, instead of running on, and the
/// caller is back within a small multiple of the budget.
#[test]
fn nested_range_loops_fail_with_timeout() {
    let budget = Duration::from_millis(100);
    let engine = engine_with(
        clock_only(budget),
        "{% for i in range(100000) %}{% for j in range(100000) %}.{% endfor %}{% endfor %}",
    );
    let started = Instant::now();
    let err = engine
        .render("t", &Empty {})
        .expect_err("a runaway render fails");
    let waited = started.elapsed();
    match &err {
        ThemeError::Timeout { template, limit } => {
            assert_eq!(template, "t");
            assert_eq!(*limit, budget);
        }
        other => panic!("expected Timeout, got {other:?}"),
    }
    assert!(err.is_budget());
    // CPU time advances slower than wall time when the machine is oversubscribed (tests run in
    // parallel), so allow far more than the budget; the runaway would run for minutes.
    assert!(
        waited < Duration::from_secs(5),
        "the caller waited {waited:?} on a {budget:?} budget"
    );
    assert!(err.to_string().contains("100 ms"), "{err}");
}

/// A timed-out worker does not run on: its next write is refused, so it stops writing within
/// moments of the timeout even though neither fuel nor the output cap would ever stop it.
#[test]
fn a_timed_out_worker_stops_at_its_next_write() {
    let ticks = std::sync::Arc::new(AtomicUsize::new(0));
    let mut engine = engine_with(
        clock_only(Duration::from_millis(50)),
        "{% for i in range(100000) %}{% for j in range(100000) %}{{ tick() }}.{% endfor %}{% endfor %}",
    );
    {
        let ticks = std::sync::Arc::clone(&ticks);
        Arc::make_mut(&mut engine.env).add_function("tick", move || {
            ticks.fetch_add(1, Ordering::Relaxed);
            String::new()
        });
    }
    let err = engine.render("t", &Empty {}).expect_err("times out");
    assert!(matches!(err, ThemeError::Timeout { .. }), "{err:?}");
    // Give the worker time to notice, then check it has stopped ticking.
    thread::sleep(Duration::from_millis(100));
    let after_stop = ticks.load(Ordering::Relaxed);
    thread::sleep(Duration::from_millis(200));
    assert_eq!(
        ticks.load(Ordering::Relaxed),
        after_stop,
        "the abandoned worker kept rendering"
    );
}

/// A loop that burns instructions fails with `OutOfFuel`, and does so deterministically: the
/// same template fails the same way on every render.
#[test]
fn burning_fuel_fails_with_out_of_fuel_every_time() {
    let limits = SandboxLimits {
        fuel: 10_000,
        // Generous, so only fuel can stop it even on a slow machine.
        render_cpu_time: Duration::from_secs(30),
        render_wall_time: Duration::from_secs(60),
        ..SandboxLimits::default()
    };
    let engine = engine_with(
        limits,
        "{% for i in range(100000) %}{% if i is even %}{% endif %}{% endfor %}",
    );
    for _ in 0..2 {
        match engine.render("t", &Empty {}) {
            Err(ThemeError::OutOfFuel { template, limit }) => {
                assert_eq!(template, "t");
                assert_eq!(limit, 10_000);
            }
            other => panic!("expected OutOfFuel, got {other:?}"),
        }
    }
}

/// The default limits stop the same runaway loop by fuel, well inside the default CPU budget.
#[test]
fn default_limits_stop_a_runaway_loop() {
    let engine = engine_with(
        SandboxLimits::default(),
        "{% for i in range(100000) %}{% for j in range(100000) %}{% endfor %}{% endfor %}",
    );
    let err = engine.render("t", &Empty {}).expect_err("runaway");
    assert!(err.is_budget(), "{err:?}");
}

/// Output is capped as it is written: a page larger than the cap fails with `OutputTooLarge`.
#[test]
fn output_past_the_cap_fails() {
    let limits = SandboxLimits {
        max_output_bytes: 1_000,
        ..SandboxLimits::default()
    };
    let engine = engine_with(limits, "{% for i in range(2000) %}x{% endfor %}");
    match engine.render("t", &Empty {}) {
        Err(ThemeError::OutputTooLarge { template, limit }) => {
            assert_eq!(template, "t");
            assert_eq!(limit, 1_000);
        }
        other => panic!("expected OutputTooLarge, got {other:?}"),
    }
    // Exactly at the cap is fine.
    let at_cap = engine_with(
        SandboxLimits {
            max_output_bytes: 1_000,
            ..SandboxLimits::default()
        },
        "{% for i in range(1000) %}x{% endfor %}",
    );
    assert_eq!(at_cap.render("t", &Empty {}).expect("render").len(), 1_000);
}

/// A function, filter or test outside the allow-list is refused when the template renders.
#[test]
fn names_outside_the_allow_list_are_refused() {
    for (source, kind) in [
        ("{{ debug() }}", minijinja::ErrorKind::UnknownFunction),
        ("{{ 'x' | indent(4) }}", minijinja::ErrorKind::UnknownFilter),
        (
            "{{ '%s' | format('x') }}",
            minijinja::ErrorKind::UnknownFilter,
        ),
        ("{{ 'x' | pprint }}", minijinja::ErrorKind::UnknownFilter),
    ] {
        let engine = engine_with(SandboxLimits::default(), source);
        match engine.render("t", &Empty {}) {
            Err(ThemeError::Template(e)) => assert_eq!(e.kind(), kind, "{source}: {e}"),
            other => panic!("{source}: expected a refusal, got {other:?}"),
        }
    }
    // A test name nobody installed is refused too.
    let engine = engine_with(SandboxLimits::default(), "{{ 1 is nonsense }}");
    match engine.render("t", &Empty {}) {
        Err(ThemeError::Template(e)) => {
            assert_eq!(e.kind(), minijinja::ErrorKind::UnknownTest, "{e}")
        }
        other => panic!("expected an unknown-test refusal, got {other:?}"),
    }
}

/// Every allow-listed name is actually installed, and nothing else answers to a name the
/// default MiniJinja environment would have had.
#[test]
fn every_allow_listed_name_is_installed() {
    for (name, _) in sandbox::ALLOWED_FILTERS {
        let engine = engine_with(
            SandboxLimits::default(),
            &format!("{{{{ {name:?} is filter }}}}"),
        );
        assert_eq!(
            engine.render("t", &Empty {}).expect("render"),
            "true",
            "filter {name}"
        );
    }
    for (name, _) in sandbox::ALLOWED_TESTS {
        let engine = engine_with(
            SandboxLimits::default(),
            &format!("{{{{ {name:?} is test }}}}"),
        );
        assert_eq!(
            engine.render("t", &Empty {}).expect("render"),
            "true",
            "test {name}"
        );
    }
    for (name, _) in sandbox::ALLOWED_FUNCTIONS {
        let engine = engine_with(
            SandboxLimits::default(),
            &format!("{{{{ {name} is defined }}}}"),
        );
        assert_eq!(
            engine.render("t", &Empty {}).expect("render"),
            "true",
            "function {name}"
        );
    }
    let engine = engine_with(
        SandboxLimits::default(),
        "{{ 'indent' is filter }} {{ 'format' is filter }} {{ debug is defined }}",
    );
    assert_eq!(
        engine.render("t", &Empty {}).expect("render"),
        "false false false"
    );
}

/// The allow-listed builtins still work as themes use them.
#[test]
fn allow_listed_builtins_render() {
    let engine = engine_with(
        SandboxLimits::default(),
        "{% set ns = namespace(n=0) %}{% for i in range(3) %}{% set ns.n = ns.n + i %}{% endfor %}\
         {{ ns.n }}|{{ [3, 1, 2] | sort | join(',') }}|{{ dict(a=1).a }}|\
         {{ [{'k': 1}, {'k': 2}] | selectattr('k', 'eq', 2) | list | length }}|\
         {{ none is none }}|{{ missing | default('d') }}",
    );
    assert_eq!(
        engine.render("t", &Empty {}).expect("render"),
        "3|1,2,3|1|1|true|d"
    );
}

/// An engine keeps rendering after one of its renders timed out, and a setter used after a
/// render (the environment is then shared with a finished worker) still takes effect.
#[test]
fn the_engine_is_usable_after_a_timeout_and_after_renders() {
    let mut engine = engine_with(
        clock_only(Duration::from_millis(50)),
        "{% for i in range(100000) %}{% for j in range(100000) %}.{% endfor %}{% endfor %}",
    );
    engine
        .add_template("ok".to_owned(), "{{ greeting }}".to_owned())
        .expect("add_template");
    assert!(matches!(
        engine.render("t", &Empty {}),
        Err(ThemeError::Timeout { .. })
    ));
    engine.set_global("greeting", &"hello");
    assert_eq!(engine.render("ok", &Empty {}).expect("render"), "hello");
}

/// An unknown template is a template error, as before, not a worker failure.
#[test]
fn an_unknown_template_is_a_template_error() {
    let engine = ThemeEngine::new(SandboxLimits::default());
    assert!(matches!(
        engine.render("missing", &Empty {}),
        Err(ThemeError::Template(_))
    ));
}
