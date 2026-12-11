//! The in-engine half of the theme sandbox: the limits every render runs under, and the
//! allow-list of functions, filters and tests a template may call.
//!
//! The environment is built from [`Environment::empty`], which carries no filters, tests or
//! globals at all, and only what this module names is installed. A MiniJinja upgrade that adds a
//! builtin therefore adds nothing to what a theme can call until it is listed here.

use std::time::Duration;

use minijinja::{AutoEscape, Environment, filters, functions, tests};

/// Limits the theme sandbox enforces on untrusted templates.
#[derive(Debug, Clone)]
pub struct SandboxLimits {
    /// Hard cap on template include/macro recursion (MiniJinja in-engine guard).
    pub recursion_limit: usize,
    /// MiniJinja's deterministic instruction budget for one render (the `fuel` feature): most
    /// instructions cost one unit. Because it counts instructions rather than time, the same
    /// template fails the same way every time, so a refusal is reproducible. A render that
    /// spends it all fails with [`ThemeError::OutOfFuel`](crate::ThemeError::OutOfFuel).
    /// Values above `isize::MAX` are treated as `isize::MAX`.
    pub fuel: u64,
    /// CPU-time budget for one render: the CPU time of the pool thread running it, counted
    /// from when it starts running there (not from when it was queued). When the render has
    /// used it all, the caller gets [`ThemeError::Timeout`](crate::ThemeError::Timeout) at
    /// once and the pool thread is told to stop (it stops at its next write to the page, and
    /// the fuel budget bounds it in any case). This backs fuel up: one slow call can spend
    /// little fuel and much time. Being CPU time, it does not count what the host does to the
    /// thread (a paused VM, stolen vCPU time, other busy threads), so it fails a template
    /// only for its own work. On platforms without a per-thread CPU clock (anything but Linux
    /// and Android) it counts wall-clock time from the start of the render instead.
    pub render_cpu_time: Duration,
    /// Wall-clock limit on how long the caller waits for one render, counted from when it is
    /// queued: the backstop that keeps a request from waiting forever on a render that never
    /// gets the CPU (a stalled host, a pool backed up behind other renders). When it passes
    /// first, the caller gets [`ThemeError::Stalled`](crate::ThemeError::Stalled), which is
    /// the host's failure rather than the template's, and the render is told to stop. Keep it
    /// far above [`render_cpu_time`](Self::render_cpu_time), so a render the host merely
    /// slowed down still finishes.
    pub render_wall_time: Duration,
    /// Maximum size of a rendered page, in bytes, enforced as the page is written: a render
    /// that would write more fails with
    /// [`ThemeError::OutputTooLarge`](crate::ThemeError::OutputTooLarge) without buffering
    /// the excess (output captured inside the template, such as a `{% set %}` block, is bounded
    /// only by fuel until it is emitted).
    pub max_output_bytes: usize,
}

impl Default for SandboxLimits {
    fn default() -> Self {
        Self {
            recursion_limit: 64,
            fuel: DEFAULT_FUEL,
            render_cpu_time: Duration::from_millis(250),
            render_wall_time: Duration::from_secs(10),
            max_output_bytes: DEFAULT_MAX_OUTPUT_BYTES,
        }
    }
}

/// The default [`SandboxLimits::fuel`]. The built-in theme's largest page (a hundred galley
/// rows under a 500-item primary and footer menu, the ceilings a site can reach) spends about
/// 58,000 units, and `ferropress-serve`'s budget tests hold it under a tenth of this. Spending
/// all of it takes about 55 ms of CPU in a release build (150 ms in a debug one), so fuel
/// normally stops a runaway loop before the 250 ms CPU-time budget does.
pub const DEFAULT_FUEL: u64 = 1_000_000;

/// The default [`SandboxLimits::max_output_bytes`]: 8 MiB, far above any real page.
pub const DEFAULT_MAX_OUTPUT_BYTES: usize = 8 * 1024 * 1024;

/// One allow-listed name and how to install the builtin bound to it under that name.
pub type Binding = (&'static str, fn(&mut Environment<'static>, &'static str));

/// The global functions a template may call (beyond those the host installs itself, such as
/// `asset_url`). `debug` is left out: it prints the engine's whole state, which is a debugging
/// aid, not page content.
pub const ALLOWED_FUNCTIONS: &[Binding] = &[
    ("range", |env, name| {
        env.add_function(name, functions::range)
    }),
    ("dict", |env, name| env.add_function(name, functions::dict)),
    ("namespace", |env, name| {
        env.add_function(name, functions::namespace)
    }),
];

/// The filters a template may use. Left out: `indent` and `format`, whose width arguments
/// turn one call into an allocation of any size the template names, and `pprint`, a
/// debugging aid. `tojson` and `urlencode` are not on the list either, whether or not a MiniJinja
/// feature compiles them in.
pub const ALLOWED_FILTERS: &[Binding] = &[
    ("safe", |env, name| env.add_filter(name, filters::safe)),
    ("escape", |env, name| env.add_filter(name, filters::escape)),
    ("e", |env, name| env.add_filter(name, filters::escape)),
    ("lower", |env, name| env.add_filter(name, filters::lower)),
    ("upper", |env, name| env.add_filter(name, filters::upper)),
    ("title", |env, name| env.add_filter(name, filters::title)),
    ("capitalize", |env, name| {
        env.add_filter(name, filters::capitalize)
    }),
    ("replace", |env, name| {
        env.add_filter(name, filters::replace)
    }),
    ("length", |env, name| env.add_filter(name, filters::length)),
    ("count", |env, name| env.add_filter(name, filters::length)),
    ("dictsort", |env, name| {
        env.add_filter(name, filters::dictsort)
    }),
    ("items", |env, name| env.add_filter(name, filters::items)),
    ("reverse", |env, name| {
        env.add_filter(name, filters::reverse)
    }),
    ("trim", |env, name| env.add_filter(name, filters::trim)),
    ("join", |env, name| env.add_filter(name, filters::join)),
    ("split", |env, name| env.add_filter(name, filters::split)),
    ("lines", |env, name| env.add_filter(name, filters::lines)),
    ("default", |env, name| {
        env.add_filter(name, filters::default)
    }),
    ("d", |env, name| env.add_filter(name, filters::default)),
    ("round", |env, name| env.add_filter(name, filters::round)),
    ("abs", |env, name| env.add_filter(name, filters::abs)),
    ("int", |env, name| env.add_filter(name, filters::int)),
    ("float", |env, name| env.add_filter(name, filters::float)),
    ("attr", |env, name| env.add_filter(name, filters::attr)),
    ("first", |env, name| env.add_filter(name, filters::first)),
    ("last", |env, name| env.add_filter(name, filters::last)),
    ("min", |env, name| env.add_filter(name, filters::min)),
    ("max", |env, name| env.add_filter(name, filters::max)),
    ("sort", |env, name| env.add_filter(name, filters::sort)),
    ("list", |env, name| env.add_filter(name, filters::list)),
    ("string", |env, name| env.add_filter(name, filters::string)),
    ("bool", |env, name| env.add_filter(name, filters::bool)),
    ("batch", |env, name| env.add_filter(name, filters::batch)),
    ("slice", |env, name| env.add_filter(name, filters::slice)),
    ("sum", |env, name| env.add_filter(name, filters::sum)),
    ("select", |env, name| env.add_filter(name, filters::select)),
    ("reject", |env, name| env.add_filter(name, filters::reject)),
    ("selectattr", |env, name| {
        env.add_filter(name, filters::selectattr)
    }),
    ("rejectattr", |env, name| {
        env.add_filter(name, filters::rejectattr)
    }),
    ("map", |env, name| env.add_filter(name, filters::map)),
    ("groupby", |env, name| {
        env.add_filter(name, filters::groupby)
    }),
    ("unique", |env, name| env.add_filter(name, filters::unique)),
    ("chain", |env, name| env.add_filter(name, filters::chain)),
    ("zip", |env, name| env.add_filter(name, filters::zip)),
];

/// The tests (`is …`) a template may use: every MiniJinja builtin test, none of which
/// allocates or loops beyond its operands.
pub const ALLOWED_TESTS: &[Binding] = &[
    ("undefined", |env, name| {
        env.add_test(name, tests::is_undefined)
    }),
    ("defined", |env, name| env.add_test(name, tests::is_defined)),
    ("none", |env, name| env.add_test(name, tests::is_none)),
    ("safe", |env, name| env.add_test(name, tests::is_safe)),
    ("escaped", |env, name| env.add_test(name, tests::is_safe)),
    ("boolean", |env, name| env.add_test(name, tests::is_boolean)),
    ("odd", |env, name| env.add_test(name, tests::is_odd)),
    ("even", |env, name| env.add_test(name, tests::is_even)),
    ("divisibleby", |env, name| {
        env.add_test(name, tests::is_divisibleby)
    }),
    ("number", |env, name| env.add_test(name, tests::is_number)),
    ("integer", |env, name| env.add_test(name, tests::is_integer)),
    ("int", |env, name| env.add_test(name, tests::is_integer)),
    ("float", |env, name| env.add_test(name, tests::is_float)),
    ("string", |env, name| env.add_test(name, tests::is_string)),
    ("sequence", |env, name| {
        env.add_test(name, tests::is_sequence)
    }),
    ("iterable", |env, name| {
        env.add_test(name, tests::is_iterable)
    }),
    ("mapping", |env, name| env.add_test(name, tests::is_mapping)),
    ("startingwith", |env, name| {
        env.add_test(name, tests::is_startingwith)
    }),
    ("endingwith", |env, name| {
        env.add_test(name, tests::is_endingwith)
    }),
    ("lower", |env, name| env.add_test(name, tests::is_lower)),
    ("upper", |env, name| env.add_test(name, tests::is_upper)),
    ("sameas", |env, name| env.add_test(name, tests::is_sameas)),
    ("eq", |env, name| env.add_test(name, tests::is_eq)),
    ("equalto", |env, name| env.add_test(name, tests::is_eq)),
    ("==", |env, name| env.add_test(name, tests::is_eq)),
    ("ne", |env, name| env.add_test(name, tests::is_ne)),
    ("!=", |env, name| env.add_test(name, tests::is_ne)),
    ("lt", |env, name| env.add_test(name, tests::is_lt)),
    ("lessthan", |env, name| env.add_test(name, tests::is_lt)),
    ("<", |env, name| env.add_test(name, tests::is_lt)),
    ("le", |env, name| env.add_test(name, tests::is_le)),
    ("<=", |env, name| env.add_test(name, tests::is_le)),
    ("gt", |env, name| env.add_test(name, tests::is_gt)),
    ("greaterthan", |env, name| env.add_test(name, tests::is_gt)),
    (">", |env, name| env.add_test(name, tests::is_gt)),
    ("ge", |env, name| env.add_test(name, tests::is_ge)),
    (">=", |env, name| env.add_test(name, tests::is_ge)),
    ("in", |env, name| env.add_test(name, tests::is_in)),
    ("true", |env, name| env.add_test(name, tests::is_true)),
    ("false", |env, name| env.add_test(name, tests::is_false)),
    ("filter", |env, name| env.add_test(name, tests::is_filter)),
    ("test", |env, name| env.add_test(name, tests::is_test)),
];

/// The fuel MiniJinja is given for a budget of `fuel`. MiniJinja keeps the remaining fuel in an
/// `isize` and converts with `as`, so a budget above `isize::MAX` would wrap negative and fail
/// every render at its first instruction; it is clamped to `isize::MAX` instead, which is
/// unbounded in practice.
fn engine_fuel(fuel: u64) -> u64 {
    fuel.min(isize::MAX.unsigned_abs() as u64)
}

/// A fresh environment holding exactly the allow-listed functions, filters and tests, with
/// the in-engine limits applied and autoescape pinned to HTML.
pub(crate) fn sandboxed_environment(limits: &SandboxLimits) -> Environment<'static> {
    let mut env = Environment::empty();
    env.set_recursion_limit(limits.recursion_limit);
    env.set_fuel(Some(engine_fuel(limits.fuel)));
    // Autoescape is pinned to HTML UNCONDITIONALLY, for every template
    // name — never MiniJinja's own extension-keyed default (which maps
    // `.html`/`.htm`/`.xml` to `Html` and everything else to `None`).
    // Every typed ctx field (widget HTML included) reaches templates
    // through this engine, so a template registered under any other name
    // must escape identically or the whole `|safe`-boundary safety story
    // silently depends on an accident of file naming. See MF19.
    env.set_auto_escape_callback(|_name| AutoEscape::Html);
    for (name, install) in ALLOWED_FUNCTIONS {
        install(&mut env, name);
    }
    for (name, install) in ALLOWED_FILTERS {
        install(&mut env, name);
    }
    for (name, install) in ALLOWED_TESTS {
        install(&mut env, name);
    }
    env
}
