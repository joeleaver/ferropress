//! Scheduled publishing: a Post or Page with status [`Status::Scheduled`] goes live
//! at its `published_at`, through the [`Scheduler`] port — a timer, never a poll.
//!
//! Going live is one store update, `status: scheduled → published`, the same write
//! a manual publish makes. So the regen loop sees an ordinary change event and
//! regenerates the entry's page, the home page, its archives and the feeds exactly
//! as it does for a manual publish; until then every public read path treats the
//! entry as unpublished (they all gate on `Published`).
//!
//! The [`ScheduledPublisher`] keeps one one-shot armed per scheduled entry:
//!   * the admin save calls [`sync`](ScheduledPublisher::sync) after it stores an
//!     entry, arming (or re-arming) a Scheduled one and disarming any other;
//!   * on server start, [`recover`](ScheduledPublisher::recover) publishes every
//!     Scheduled entry already due (its time passed while the server was down) and
//!     re-arms the rest — the timers themselves live only in memory.
//!
//! A firing re-reads the entry under [`lock_writes`](ScheduledPublisher::lock_writes),
//! the lock the admin's post/page saves hold across their read-check-write, so a
//! fire and a save of the same entry can't interleave: whichever runs second sees
//! the other's result. A firing that finds the entry no longer Scheduled does
//! nothing; one that is early (a timer that woke before the date, or a date moved
//! later) re-arms for the stored date.

use std::collections::HashMap;
use std::sync::{Arc, Weak};

use parking_lot::Mutex;
use tokio::sync::MutexGuard;

use ferropress_core::error::{CoreError, Result};
use ferropress_core::ports::{BoxFuture, ScheduleId, ScheduledJob, Scheduler};
use ferropress_core::publish::{DATED_TYPES, published_at};
use ferropress_core::query::{Compare, FilterSpec};
use ferropress_core::status::Status;
use ferropress_core::store::RhypeStore;
use ferropress_core::value::{FieldMap, ObjectId, TypeName, Value};

use crate::Clock;

#[cfg(any(test, feature = "test-support"))]
mod manual;
#[cfg(any(test, feature = "test-support"))]
pub use manual::ManualScheduler;

#[cfg(test)]
mod tests;

/// What one firing did to its entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fired {
    /// It was Scheduled and due: it is now Published.
    Published,
    /// It is Scheduled for later than now: re-armed for that instant.
    Rearmed(i64),
    /// It is no longer Scheduled (published, unscheduled or trashed by an edit).
    NotScheduled,
    /// It is Scheduled with no publish date, so there is no time to publish it at.
    /// Left as it is (invisible) for an editor to date.
    Undated,
    /// It no longer exists.
    Gone,
}

/// What [`ScheduledPublisher::recover`] did on start.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Recovery {
    /// Due while the server was down: published now.
    pub published: usize,
    /// Still in the future: armed.
    pub armed: usize,
    /// Scheduled with no date: left alone (see [`Fired::Undated`]).
    pub undated: usize,
}

/// Publishes Scheduled posts and pages at their time. See the module docs.
pub struct ScheduledPublisher {
    store: Arc<dyn RhypeStore>,
    scheduler: Arc<dyn Scheduler>,
    clock: Clock,
    /// Held by a firing and by every admin post/page save across its read-check-write.
    writes: tokio::sync::Mutex<()>,
    /// The one-shot armed for each scheduled entry, keyed by (type, id).
    armed: Mutex<HashMap<(&'static str, ObjectId), ScheduleId>>,
    /// Itself, for the jobs it hands the scheduler (a strong handle would keep the
    /// publisher alive through the scheduler it owns).
    me: Weak<ScheduledPublisher>,
}

impl ScheduledPublisher {
    pub fn new(
        store: Arc<dyn RhypeStore>,
        scheduler: Arc<dyn Scheduler>,
        clock: Clock,
    ) -> Arc<Self> {
        Arc::new_cyclic(|me| Self {
            store,
            scheduler,
            clock,
            writes: tokio::sync::Mutex::new(()),
            armed: Mutex::new(HashMap::new()),
            me: me.clone(),
        })
    }

    /// The clock firings compare publish dates with.
    pub fn clock(&self) -> &Clock {
        &self.clock
    }

    /// Serialize a post/page write with firings. The admin save holds this from
    /// before it reads the stored entry until after [`sync`](Self::sync).
    pub async fn lock_writes(&self) -> MutexGuard<'_, ()> {
        self.writes.lock().await
    }

    /// After an entry of `type_name` was stored as `status` with publish date `at`:
    /// arm its one-shot if it is Scheduled and dated, else disarm any it had.
    pub async fn sync(
        &self,
        type_name: &'static str,
        id: ObjectId,
        status: Status,
        at: Option<i64>,
    ) -> Result<()> {
        match (status, at) {
            (Status::Scheduled, Some(at)) => self.arm(type_name, id, at).await,
            _ => self.disarm(type_name, id).await,
        }
    }

    /// Publish every Scheduled post and page that is already due and arm the rest.
    /// Run once on server start, before the site takes requests.
    pub async fn recover(&self) -> Result<Recovery> {
        let mut report = Recovery::default();
        for type_name in DATED_TYPES {
            let rows = self
                .store
                .filter(FilterSpec {
                    type_name: TypeName::from(type_name),
                    field: "status".to_owned(),
                    op: Compare::Eq,
                    value: Value::String(Status::Scheduled.as_str().to_owned()),
                    limit: None,
                })
                .await?;
            for row in rows {
                match self.fire(type_name, row.id).await? {
                    Fired::Published => report.published += 1,
                    Fired::Rearmed(_) => report.armed += 1,
                    Fired::Undated => report.undated += 1,
                    Fired::NotScheduled | Fired::Gone => {}
                }
            }
        }
        Ok(report)
    }

    /// The scheduled job: publish the entry if it is still Scheduled and due.
    ///
    /// Boxed with an explicit `Send`: a firing may arm a job that fires again, and
    /// the compiler can't prove `Send` through that cycle of opaque futures.
    pub fn fire(&self, type_name: &'static str, id: ObjectId) -> BoxFuture<'_, Result<Fired>> {
        Box::pin(self.fire_now(type_name, id))
    }

    async fn fire_now(&self, type_name: &'static str, id: ObjectId) -> Result<Fired> {
        let _writes = self.lock_writes().await;
        // Under the lock, the one-shot armed for this entry is the one running this
        // firing (a save that re-armed it would have cancelled this task while it
        // waited for the lock). Forget it rather than cancel it: cancelling would
        // abort this very task.
        self.armed.lock().remove(&(type_name, id));
        let ty = TypeName::from(type_name);
        let row = match self.store.get(&ty, id).await {
            Ok(row) => row,
            Err(CoreError::NotFound { .. }) => return Ok(Fired::Gone),
            Err(e) => return Err(e),
        };
        let scheduled = matches!(
            row.get("status"),
            Some(Value::String(s)) if s == Status::Scheduled.as_str()
        );
        if !scheduled {
            return Ok(Fired::NotScheduled);
        }
        let Some(at) = published_at(&row) else {
            tracing::warn!(
                type_name,
                id = id.0,
                "a scheduled entry has no publish date; left unpublished"
            );
            return Ok(Fired::Undated);
        };
        let now = self.clock.now_millis();
        if at > now {
            self.schedule(type_name, id, at).await?;
            return Ok(Fired::Rearmed(at));
        }
        let mut patch = FieldMap::new();
        patch.insert(
            "status".to_owned(),
            Value::String(Status::Published.as_str().to_owned()),
        );
        patch.insert("updated_at".to_owned(), Value::DateTime(now));
        self.store.update(&ty, id, patch).await?;
        tracing::info!(type_name, id = id.0, "scheduled entry published");
        Ok(Fired::Published)
    }

    /// Arm (or re-arm) the entry's one-shot for `at`, replacing any it had.
    async fn arm(&self, type_name: &'static str, id: ObjectId, at: i64) -> Result<()> {
        self.disarm(type_name, id).await?;
        self.schedule(type_name, id, at).await
    }

    /// Register a one-shot firing the entry at `at` and record it as the entry's.
    async fn schedule(&self, type_name: &'static str, id: ObjectId, at: i64) -> Result<()> {
        let me = self.me.clone();
        let job: ScheduledJob = Box::new(move || {
            let me = me.clone();
            Box::pin(async move {
                match me.upgrade() {
                    Some(publisher) => publisher.fire(type_name, id).await.map(|_| ()),
                    // The publisher is gone (the server is shutting down).
                    None => Ok(()),
                }
            })
        });
        let schedule = self.scheduler.schedule_once(at, job).await?;
        self.armed.lock().insert((type_name, id), schedule);
        Ok(())
    }

    /// Cancel the entry's one-shot, if it has one.
    async fn disarm(&self, type_name: &'static str, id: ObjectId) -> Result<()> {
        let previous = self.armed.lock().remove(&(type_name, id));
        match previous {
            Some(schedule) => self.scheduler.cancel(schedule).await,
            None => Ok(()),
        }
    }
}
