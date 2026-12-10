//! How far a running import has got, for whoever watches it (the admin screen, MCP's
//! `get_import_job`): which step, and how many of that step's objects are done.

use std::sync::Mutex;

use serde::Serialize;

/// The steps of an import, in order.
pub const STEPS: [&str; 7] = [
    "authors",
    "terms",
    "media",
    "entries",
    "comments",
    "menus",
    "redirects",
];

/// Where an import is, as last reported.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct ProgressSnapshot {
    /// The permission preflight's dry run, not the import itself.
    pub checking: bool,
    /// The step under way (one of [`STEPS`]), empty before the first.
    pub step: &'static str,
    /// Its position in [`STEPS`], from 1; 0 before the first.
    pub step_number: usize,
    pub steps: usize,
    /// The step's objects done so far, and how many it has (0 when it does not know).
    pub done: usize,
    pub total: usize,
}

/// A running import's progress, shared between the run and its watchers.
#[derive(Debug, Default)]
pub struct Progress(Mutex<ProgressSnapshot>);

impl Progress {
    pub fn snapshot(&self) -> ProgressSnapshot {
        self.lock().clone()
    }

    /// A step begins, with `total` objects.
    pub(super) fn step(&self, checking: bool, step: &'static str, total: usize) {
        let number = STEPS.iter().position(|s| *s == step).map_or(0, |i| i + 1);
        *self.lock() = ProgressSnapshot {
            checking,
            step,
            step_number: number,
            steps: STEPS.len(),
            done: 0,
            total,
        };
    }

    /// One more of the step's objects is done.
    pub(super) fn tick(&self) {
        let mut p = self.lock();
        p.done += 1;
        p.total = p.total.max(p.done);
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, ProgressSnapshot> {
        // A watcher that panicked mid-read leaves nothing half-written: take it as is.
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
}
