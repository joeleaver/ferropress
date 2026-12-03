//! A [`Scheduler`] whose one-shots fire only when the test says the time has come —
//! the scheduled-publish tests set a [`ManualTime`](crate::ManualTime) and call
//! [`ManualScheduler::run_due`] instead of sleeping. Built for tests (the
//! `test-support` feature); production uses `ferropress-sched-tokiocron`.

use std::sync::{Arc, Mutex};

use async_trait::async_trait;

use ferropress_core::error::{CoreError, Result};
use ferropress_core::ports::{ScheduleId, ScheduledJob, Scheduler};

/// One registered one-shot.
struct Pending {
    id: u64,
    at: i64,
    job: Arc<ScheduledJob>,
}

#[derive(Default)]
struct State {
    next_id: u64,
    pending: Vec<Pending>,
}

/// Holds one-shots until [`run_due`](Self::run_due) runs the ones that are due.
#[derive(Clone, Default)]
pub struct ManualScheduler {
    state: Arc<Mutex<State>>,
}

impl ManualScheduler {
    pub fn new() -> Self {
        Self::default()
    }

    /// The instants of every one-shot still waiting, earliest first.
    pub fn pending(&self) -> Vec<i64> {
        let mut at: Vec<i64> = self.lock().pending.iter().map(|p| p.at).collect();
        at.sort_unstable();
        at
    }

    /// Run every one-shot due at `now` (including any a job re-arms for a time that is
    /// already due), earliest first. Returns how many ran.
    pub async fn run_due(&self, now: i64) -> usize {
        let mut ran = 0;
        loop {
            let next = {
                let mut state = self.lock();
                let due = state
                    .pending
                    .iter()
                    .enumerate()
                    .filter(|(_, p)| p.at <= now)
                    .min_by_key(|(_, p)| p.at)
                    .map(|(i, _)| i);
                due.map(|i| state.pending.remove(i))
            };
            let Some(job) = next else {
                return ran;
            };
            (job.job)()
                .await
                .unwrap_or_else(|e| panic!("scheduled job {} failed: {e}", job.id));
            ran += 1;
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().expect("manual scheduler state")
    }
}

#[async_trait]
impl Scheduler for ManualScheduler {
    async fn schedule(&self, _cron_expr: &str, _job: ScheduledJob) -> Result<ScheduleId> {
        Err(CoreError::Validation(
            "the manual scheduler runs one-shots only".to_owned(),
        ))
    }

    async fn schedule_once(&self, at_unix_millis: i64, job: ScheduledJob) -> Result<ScheduleId> {
        let mut state = self.lock();
        let id = state.next_id;
        state.next_id += 1;
        state.pending.push(Pending {
            id,
            at: at_unix_millis,
            job: Arc::new(job),
        });
        Ok(ScheduleId(id))
    }

    async fn cancel(&self, id: ScheduleId) -> Result<()> {
        self.lock().pending.retain(|p| p.id != id.0);
        Ok(())
    }
}
