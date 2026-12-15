//! The retention sweep (`docs/design/forms.md`, 3.4, decision D4): deletes the
//! submissions each form's `retention` no longer keeps, hourly.
//!
//! - `{days: N}` (180 by default): N days after it was submitted.
//! - `forever`: kept until deleted by hand.
//! - `until_delivered`: once it has deliveries and every one is `done`. One with a `dead`
//!   delivery is kept [`DEAD_KEEP_DAYS`] days after its last delivery died, so the owner
//!   can see and retry it; one with a `held` delivery (or, having been stored before the
//!   form had actions, none at all) by the default `{days: 180}` rule.
//! - Spam: [`SPAM_DAYS`] days, whatever the setting.
//!
//! Whatever the rule, a submission with a `pending` or `running` delivery is never
//! deleted: a short retention can't cut a delivery short. The sweep waits until it ends.
//! A form's setting is read at each sweep, so a shortened retention applies to existing
//! submissions at the next one.
//!
//! Each deletion is its own transaction, guarded on the submission's verdict and on
//! every delivery's state and attempt count as the sweep read them: a submission marked
//! not spam, or a delivery retried, in between keeps it until the next sweep decides
//! again. Its deliveries go with it (`@on_delete(cascade)`). No IP address is stored to
//! begin with (D4), so there is none to sweep.

use std::sync::Arc;

use ferropress_core::CoreError;
use ferropress_core::forms::{
    DeliveryState, FORM_DELIVERY_TYPE, FORM_SUBMISSION_TYPE, FORM_TYPE, RETENTION_DAYS_DEFAULT,
    Retention, Verdict,
};
use ferropress_core::ports::{ScheduleId, Scheduler};
use ferropress_core::query::Edge;
use ferropress_core::store::RhypeStore;
use ferropress_core::txn::{Conflict, Guard, GuardValue, Transaction};
use ferropress_core::value::{FieldMap, Object, ObjectId, TypeName, Value};

use super::delivery::DeliveryRecord;
use super::{FormError, FormRecord};
use crate::Clock;

/// How long spam is kept, in days.
pub const SPAM_DAYS: u32 = 7;
/// How long an `until_delivered` submission with a dead delivery is kept after its last
/// delivery died, in days.
pub const DEAD_KEEP_DAYS: u32 = 30;
/// When the sweep runs: at the top of every hour.
pub const SWEEP_CRON: &str = "0 0 * * * *";
/// How many submissions are read at once.
const CHUNK: usize = 200;
const DAY_MS: i64 = 24 * 60 * 60 * 1000;

/// What a sweep did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SweepReport {
    /// Submissions deleted.
    pub deleted: usize,
    /// Submissions due for deletion but kept: a delivery is still pending or running.
    pub waiting_on_delivery: usize,
    /// Submissions due for deletion that changed while the sweep looked (decided again
    /// next time).
    pub changed: usize,
}

/// Delete every submission its form's retention no longer keeps, as of `now`.
pub async fn sweep(store: &dyn RhypeStore, now: i64) -> Result<SweepReport, FormError> {
    let mut report = SweepReport::default();
    for row in store.scan(&TypeName::from(FORM_TYPE)).await? {
        let form = FormRecord::from_object(&row)?;
        let ids: Vec<ObjectId> = links(store, FORM_TYPE, form.id, "submissions")
            .await?
            .into_iter()
            .collect();
        for chunk in ids.chunks(CHUNK) {
            let rows = store
                .get_many(&TypeName::from(FORM_SUBMISSION_TYPE), chunk)
                .await?;
            for submission in rows {
                sweep_one(
                    store,
                    &submission,
                    form.settings.retention,
                    now,
                    &mut report,
                )
                .await?;
            }
        }
    }
    Ok(report)
}

/// Run [`sweep`] at every [`SWEEP_CRON`] tick, reading the time from `clock`.
pub async fn schedule_sweep(
    scheduler: &dyn Scheduler,
    store: Arc<dyn RhypeStore>,
    clock: Clock,
) -> Result<ScheduleId, CoreError> {
    scheduler
        .schedule(
            SWEEP_CRON,
            Box::new(move || {
                let store = Arc::clone(&store);
                let clock = clock.clone();
                Box::pin(async move {
                    run_logged(store.as_ref(), clock.now_millis()).await;
                    Ok(())
                })
            }),
        )
        .await
}

/// Run a sweep and log what it did (a failure is logged, never fatal: the next sweep
/// tries again).
pub async fn run_logged(store: &dyn RhypeStore, now: i64) {
    match sweep(store, now).await {
        Ok(report) if report == SweepReport::default() => {}
        Ok(report) => tracing::info!(
            deleted = report.deleted,
            waiting_on_delivery = report.waiting_on_delivery,
            changed = report.changed,
            "form retention sweep"
        ),
        Err(e) => tracing::warn!(error = %e, "form retention sweep failed"),
    }
}

/// Whether the sweep deletes a submission, before its deliveries are read.
enum Rule {
    Keep,
    /// Due by age: delete unless a delivery is in flight.
    Due,
    /// `until_delivered`: decided by its deliveries.
    ByDeliveries,
}

async fn sweep_one(
    store: &dyn RhypeStore,
    submission: &Object,
    retention: Retention,
    now: i64,
    report: &mut SweepReport,
) -> Result<(), FormError> {
    let Some(created_at) = submission.get("created_at").and_then(Value::as_datetime) else {
        return Ok(());
    };
    let verdict = match submission.get("verdict") {
        Some(Value::String(v)) => v.clone(),
        _ => return Ok(()),
    };
    let older_than = |days: u32| now - created_at >= i64::from(days) * DAY_MS;
    let rule = if Verdict::parse(&verdict) == Some(Verdict::Spam) && older_than(SPAM_DAYS) {
        Rule::Due
    } else {
        match retention {
            Retention::Days(days) if older_than(days) => Rule::Due,
            Retention::Days(_) | Retention::Forever => Rule::Keep,
            Retention::UntilDelivered => Rule::ByDeliveries,
        }
    };
    if matches!(rule, Rule::Keep) {
        return Ok(());
    }
    let ids = links(store, FORM_SUBMISSION_TYPE, submission.id, "deliveries").await?;
    let deliveries = store
        .get_many(&TypeName::from(FORM_DELIVERY_TYPE), &ids)
        .await?
        .iter()
        .map(DeliveryRecord::from_object)
        .collect::<Result<Vec<_>, _>>()?;
    let due = match rule {
        Rule::Keep => false,
        Rule::Due => true,
        Rule::ByDeliveries => until_delivered_due(&deliveries, older_than, now),
    };
    if !due {
        return Ok(());
    }
    if deliveries.iter().any(|d| d.state.in_flight()) {
        report.waiting_on_delivery += 1;
        return Ok(());
    }
    let mut txn = Transaction::new();
    for d in &deliveries {
        // A no-op write whose guard pins the state the decision was made on.
        txn.update_if(
            FORM_DELIVERY_TYPE,
            d.id,
            FieldMap::from([(
                "state".to_owned(),
                Value::String(d.state.as_str().to_owned()),
            )]),
            Guard::field_eq("state", GuardValue::String(d.state.as_str().to_owned()))
                .and_eq("attempts", GuardValue::U32(d.attempts)),
        );
    }
    txn.delete_if(
        FORM_SUBMISSION_TYPE,
        submission.id,
        Guard::field_eq("verdict", GuardValue::String(verdict)),
    );
    match store.transaction(txn).await {
        Ok(_) => report.deleted += 1,
        Err(CoreError::Conflict(Conflict::Guard { .. }) | CoreError::NotFound { .. }) => {
            report.changed += 1;
        }
        Err(e) => return Err(e.into()),
    }
    Ok(())
}

/// Whether an `until_delivered` submission with `deliveries` is due (module docs).
fn until_delivered_due(
    deliveries: &[DeliveryRecord],
    older_than: impl Fn(u32) -> bool,
    now: i64,
) -> bool {
    let any = |state| deliveries.iter().any(|d| d.state == state);
    if deliveries.is_empty() || any(DeliveryState::Held) {
        return older_than(RETENTION_DAYS_DEFAULT);
    }
    if any(DeliveryState::Dead) {
        let last_death = deliveries
            .iter()
            .filter(|d| d.state == DeliveryState::Dead)
            .map(|d| d.updated_at)
            .max()
            .unwrap_or(now);
        return now - last_death >= i64::from(DEAD_KEEP_DAYS) * DAY_MS;
    }
    deliveries.iter().all(|d| d.state == DeliveryState::Done)
}

async fn links(
    store: &dyn RhypeStore,
    type_name: &str,
    id: ObjectId,
    field: &str,
) -> Result<Vec<ObjectId>, FormError> {
    Ok(store
        .get_links(&Edge {
            type_name: TypeName::from(type_name),
            id,
            field: field.to_owned(),
        })
        .await?
        .into_iter()
        .map(|(id, _)| id)
        .collect())
}

#[cfg(test)]
#[path = "retention_tests.rs"]
mod tests;
