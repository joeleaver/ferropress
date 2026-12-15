//! The delivery worker (module docs in `super`).

use std::sync::Arc;
use std::time::Duration;

use ferropress_core::CoreError;
use ferropress_core::forms::{
    ActionKind, DeliveryState, FORM_DELIVERY_TYPE, FORM_SUBMISSION_TYPE, parse_actions,
};
use ferropress_core::query::Edge;
use ferropress_core::store::RhypeStore;
use ferropress_core::txn::{Conflict, Guard, GuardValue, Transaction};
use ferropress_core::value::{FieldMap, ObjectId, TypeName, Value};
use futures_util::StreamExt;
use time::format_description::well_known::Rfc3339;
use tokio::sync::Notify;

use super::record::{jitter, retry_delay};
use super::{
    ActionRunner, AttemptResult, DeliveryJob, DeliveryRecord, LEASE, LogEntry, Outcome, RUN_TIMEOUT,
};
use crate::Clock;
use crate::forms::{FormError, FormRecord, StoredDefinition};

/// The most deliveries one pass claims.
const BATCH: usize = 32;
/// The most attempts one worker runs at once.
pub(super) const CONCURRENCY: usize = 8;
/// The longest the worker sleeps between passes: deliveries another instance stored, and
/// retries coming due, are picked up within this.
const POLL: Duration = Duration::from_secs(15);

/// What one pass did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TickReport {
    /// Deliveries this pass claimed and ran.
    pub claimed: usize,
    pub done: usize,
    /// Went back to `pending` for a later attempt.
    pub retried: usize,
    /// Went `dead` (out of attempts, `failed`, or the action removed).
    pub dead: usize,
    /// Results dropped: the row was gone, or another worker held it by then.
    pub dropped: usize,
    /// Running deliveries whose lease had expired (their worker stopped).
    pub expired: usize,
}

impl TickReport {
    fn add(&mut self, other: TickReport) {
        self.claimed += other.claimed;
        self.done += other.done;
        self.retried += other.retried;
        self.dead += other.dead;
        self.dropped += other.dropped;
        self.expired += other.expired;
    }
}

/// Wakes the worker at once, for a delivery just stored (intake calls it after its
/// transaction commits). Cheap to clone.
#[derive(Clone)]
pub struct DeliveryWaker(Arc<Notify>);

impl DeliveryWaker {
    /// Run due deliveries now instead of at the next poll.
    pub fn wake(&self) {
        self.0.notify_one();
    }
}

/// Runs due deliveries (module docs in `super`).
pub struct DeliveryWorker {
    store: Arc<dyn RhypeStore>,
    clock: Clock,
    webhook: Arc<dyn ActionRunner>,
    plugins: Option<Arc<dyn ActionRunner>>,
    wake: Arc<Notify>,
}

/// Where an attempt's inputs came from.
enum Prepared {
    Job(Box<DeliveryJob>),
    /// The submission is gone: nothing to record.
    Gone,
    /// The attempt can't run; record this result instead.
    Result(AttemptResult),
}

impl DeliveryWorker {
    /// A worker over `store`, running webhooks with `webhook`.
    pub fn new(store: Arc<dyn RhypeStore>, clock: Clock, webhook: Arc<dyn ActionRunner>) -> Self {
        Self {
            store,
            clock,
            webhook,
            plugins: None,
            wake: Arc::new(Notify::new()),
        }
    }

    /// Run plugin actions (`plugin:<id>/<name>`) with `runner` (the plugin host's
    /// `form_actions` dispatcher). Without one, a plugin action's attempts are retried
    /// with a message saying no plugin host runs them.
    pub fn with_plugin_actions(mut self, runner: Arc<dyn ActionRunner>) -> Self {
        self.plugins = Some(runner);
        self
    }

    /// The handle that wakes this worker.
    pub fn waker(&self) -> DeliveryWaker {
        DeliveryWaker(Arc::clone(&self.wake))
    }

    /// Run forever: a pass, then sleep until woken, the next delivery comes due, or
    /// [`POLL`] passes, whichever is first.
    pub async fn run(self: Arc<Self>) {
        loop {
            let pause = match self.run_due().await {
                Ok(report) if report.claimed == BATCH => Duration::ZERO,
                Ok(_) => self.until_next_due().await.unwrap_or(POLL).min(POLL),
                Err(e) => {
                    tracing::warn!(error = %e, "form delivery pass failed; retrying");
                    POLL
                }
            };
            if !pause.is_zero() {
                tokio::select! {
                    () = self.wake.notified() => {}
                    () = tokio::time::sleep(pause) => {}
                }
            }
        }
    }

    /// One pass: settle expired leases, then claim and run what is due.
    pub async fn run_due(&self) -> Result<TickReport, FormError> {
        let now = self.clock.now_millis();
        let mut report = TickReport::default();
        for rec in super::manage::in_state(self.store.as_ref(), DeliveryState::Running).await? {
            if rec.lease_until <= now {
                report.expired += 1;
                let stopped = AttemptResult::new(
                    Outcome::Retry { after: None },
                    None,
                    "the attempt did not finish: its worker stopped",
                );
                self.record(&rec, stopped, &mut report).await;
            }
        }
        let mut due: Vec<_> = super::manage::in_state(self.store.as_ref(), DeliveryState::Pending)
            .await?
            .into_iter()
            .filter(|rec| rec.next_attempt_at <= now)
            .collect();
        due.sort_by_key(|rec| (rec.next_attempt_at, rec.id));
        due.truncate(BATCH);
        // Each delivery is claimed only when a slot is free to run it, and its result is
        // recorded as soon as it ends: its lease covers its own attempt, never a wait
        // behind others.
        let passes: Vec<_> = futures_util::stream::iter(due)
            .map(|rec| self.claim_run_record(rec))
            .buffer_unordered(CONCURRENCY)
            .collect()
            .await;
        for pass in passes {
            report.add(pass?);
        }
        Ok(report)
    }

    /// Claim `rec`, run it and record the result; a claim lost to another worker does
    /// nothing.
    async fn claim_run_record(&self, rec: DeliveryRecord) -> Result<TickReport, FormError> {
        let mut report = TickReport::default();
        let Some(rec) = self.claim(rec, self.clock.now_millis()).await? else {
            return Ok(report);
        };
        report.claimed = 1;
        match self.attempt(&rec).await {
            Some(result) => self.record(&rec, result, &mut report).await,
            None => report.dropped += 1,
        }
        Ok(report)
    }

    /// How long until the earliest pending delivery is due.
    async fn until_next_due(&self) -> Option<Duration> {
        let pending = super::manage::in_state(self.store.as_ref(), DeliveryState::Pending)
            .await
            .ok()?;
        let next = pending.iter().map(|rec| rec.next_attempt_at).min()?;
        let wait = next.saturating_sub(self.clock.now_millis()).max(0);
        Some(Duration::from_millis(u64::try_from(wait).unwrap_or(0)))
    }

    /// Claim `rec` for its next attempt, or `None` if another worker (or the owner) got
    /// to it first.
    async fn claim(
        &self,
        rec: DeliveryRecord,
        now: i64,
    ) -> Result<Option<DeliveryRecord>, FormError> {
        let attempts = rec.attempts + 1;
        let lease_until = now + LEASE.as_millis() as i64;
        let mut txn = Transaction::new();
        txn.update_if(
            FORM_DELIVERY_TYPE,
            rec.id,
            FieldMap::from([
                (
                    "state".to_owned(),
                    Value::String(DeliveryState::Running.as_str().to_owned()),
                ),
                ("attempts".to_owned(), Value::U32(attempts)),
                ("lease_until".to_owned(), Value::DateTime(lease_until)),
                ("updated_at".to_owned(), Value::DateTime(now)),
            ]),
            held_as(DeliveryState::Pending, rec.attempts),
        );
        match self.store.transaction(txn).await {
            Ok(_) => Ok(Some(DeliveryRecord {
                state: DeliveryState::Running,
                attempts,
                lease_until,
                updated_at: now,
                ..rec
            })),
            Err(CoreError::Conflict(Conflict::Guard { .. })) => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    /// Run one claimed attempt. `None`: the submission is gone, so there is nothing to
    /// record.
    async fn attempt(&self, rec: &DeliveryRecord) -> Option<AttemptResult> {
        let job = match self.prepare(rec).await {
            Ok(Prepared::Job(job)) => job,
            Ok(Prepared::Gone) => return None,
            Ok(Prepared::Result(result)) => return Some(result),
            Err(e) => {
                tracing::warn!(delivery = %rec.key, error = %e, "reading a delivery's submission failed");
                return Some(AttemptResult::new(
                    Outcome::Retry { after: None },
                    None,
                    "the submission could not be read from the store",
                ));
            }
        };
        let runner = match &job.action.kind {
            ActionKind::Webhook => &self.webhook,
            ActionKind::Plugin { plugin, .. } => match &self.plugins {
                Some(runner) => runner,
                None => {
                    return Some(AttemptResult::new(
                        Outcome::Retry { after: None },
                        None,
                        format!("plugin actions are not running on this server ({plugin})"),
                    ));
                }
            },
        };
        Some(
            tokio::time::timeout(RUN_TIMEOUT, runner.run(&job))
                .await
                .unwrap_or_else(|_| {
                    AttemptResult::new(
                        Outcome::Retry { after: None },
                        None,
                        format!("the action took more than {} s", RUN_TIMEOUT.as_secs()),
                    )
                }),
        )
    }

    /// Read what an attempt of `rec` sends.
    async fn prepare(&self, rec: &DeliveryRecord) -> Result<Prepared, FormError> {
        let Some(submission_id) = self.link(FORM_DELIVERY_TYPE, rec.id, "submission").await? else {
            return Ok(Prepared::Gone);
        };
        let submission = match self
            .store
            .get(&TypeName::from(FORM_SUBMISSION_TYPE), submission_id)
            .await
        {
            Ok(row) => row,
            Err(CoreError::NotFound { .. }) => return Ok(Prepared::Gone),
            Err(e) => return Err(e.into()),
        };
        let (Some(form_id), Some(definition_id)) = (
            self.link(FORM_SUBMISSION_TYPE, submission_id, "form")
                .await?,
            self.link(FORM_SUBMISSION_TYPE, submission_id, "definition")
                .await?,
        ) else {
            return Ok(Prepared::Gone);
        };
        let form = FormRecord::from_object(
            &self
                .store
                .get(&TypeName::from(ferropress_core::forms::FORM_TYPE), form_id)
                .await?,
        )?;
        let definition = StoredDefinition::from_object(
            &self
                .store
                .get(
                    &TypeName::from(ferropress_core::forms::FORM_DEFINITION_TYPE),
                    definition_id,
                )
                .await?,
        )?;
        let action = parse_actions(&form.actions)?
            .into_iter()
            .find(|action| action.id == rec.action);
        let Some(action) = action else {
            return Ok(Prepared::Result(AttemptResult::new(
                Outcome::Failed,
                None,
                "action removed",
            )));
        };
        let created_at = submission
            .get("created_at")
            .and_then(Value::as_datetime)
            .map(|ms| {
                crate::datefmt::millis_to_utc(ms)
                    .format(&Rfc3339)
                    .unwrap_or_default()
            });
        let string = |field: &str| match submission.get(field) {
            Some(Value::String(s)) => serde_json::Value::String(s.clone()),
            _ => serde_json::Value::Null,
        };
        let fields: Vec<_> = definition
            .fields
            .iter()
            .map(|field| {
                let control = serde_json::to_value(&field.control).unwrap_or_default();
                serde_json::json!({
                    "name": field.name,
                    "label": field.label,
                    "type": control.get("type").cloned().unwrap_or_default(),
                })
            })
            .collect();
        let values = match submission.get("values") {
            Some(Value::Json(values)) => values.clone(),
            _ => serde_json::json!({}),
        };
        let payload = serde_json::json!({
            "type": "form.submission",
            "delivery": rec.key,
            "attempt": rec.attempts,
            "form": {"uuid": form.uuid, "title": form.title},
            "submission": {
                "uuid": string("uuid"),
                "created_at": created_at,
                "verdict": string("verdict"),
                "source_path": string("source_path"),
                "fields": fields,
                "values": values,
            },
        });
        Ok(Prepared::Job(Box::new(DeliveryJob {
            key: rec.key.clone(),
            attempt: rec.attempts,
            form_uuid: form.uuid,
            action,
            payload,
        })))
    }

    async fn link(
        &self,
        type_name: &str,
        id: ObjectId,
        field: &str,
    ) -> Result<Option<ObjectId>, FormError> {
        Ok(self
            .store
            .get_links(&Edge {
                type_name: TypeName::from(type_name),
                id,
                field: field.to_owned(),
            })
            .await?
            .first()
            .map(|(id, _)| *id))
    }

    /// Record `result` for the attempt `rec` holds, unless the row moved on (gone, or
    /// another worker reclaimed it after this one's lease expired).
    async fn record(&self, rec: &DeliveryRecord, result: AttemptResult, report: &mut TickReport) {
        let now = self.clock.now_millis();
        let (state, next) = match result.outcome {
            Outcome::Done => (DeliveryState::Done, now),
            Outcome::Failed => (DeliveryState::Dead, now),
            Outcome::Retry { after } => match retry_delay(rec.attempts, after, jitter()) {
                Some(delay) => (
                    DeliveryState::Pending,
                    now.saturating_add(i64::try_from(delay.as_millis()).unwrap_or(i64::MAX)),
                ),
                None => (DeliveryState::Dead, now),
            },
        };
        let entry = LogEntry::new(now, result.outcome.as_str(), result.status, &result.message);
        let mut txn = Transaction::new();
        txn.update_if(
            FORM_DELIVERY_TYPE,
            rec.id,
            FieldMap::from([
                ("state".to_owned(), Value::String(state.as_str().to_owned())),
                ("next_attempt_at".to_owned(), Value::DateTime(next)),
                ("lease_until".to_owned(), Value::DateTime(now)),
                ("log".to_owned(), Value::Json(rec.log_with(entry))),
                ("updated_at".to_owned(), Value::DateTime(now)),
            ]),
            held_as(DeliveryState::Running, rec.attempts),
        );
        match self.store.transaction(txn).await {
            Ok(_) => match state {
                DeliveryState::Done => report.done += 1,
                DeliveryState::Pending => report.retried += 1,
                _ => report.dead += 1,
            },
            Err(CoreError::Conflict(Conflict::Guard { .. })) => report.dropped += 1,
            Err(e) => {
                // The lease runs out and the attempt is made again: at least once.
                tracing::warn!(delivery = %rec.key, error = %e, "recording a delivery attempt failed");
                report.dropped += 1;
            }
        }
    }
}

/// The guard that a delivery is still in `state` at attempt count `attempts`.
fn held_as(state: DeliveryState, attempts: u32) -> Guard {
    Guard::field_eq("state", GuardValue::String(state.as_str().to_owned()))
        .and_eq("attempts", GuardValue::U32(attempts))
}
