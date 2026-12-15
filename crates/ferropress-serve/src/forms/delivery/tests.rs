//! The delivery worker and the owner's controls, against an embedded store with a
//! scripted runner.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use serde_json::json;

use ferropress_core::forms::{
    DeliveryState, FORM_DELIVERY_TYPE, FORM_SUBMISSION_TYPE, Retention, Verdict,
};
use ferropress_core::store::RhypeStore;
use ferropress_core::value::{FieldMap, TypeName, Value};

use super::manage::{deliveries_of, delivery, end_action_deliveries, release_held, retry_delivery};
use super::*;
use crate::forms::test_support::{form, store, submit};
use crate::{Clock, ManualTime};

const T0: i64 = 1_700_000_000_000;

/// Something to do in the middle of an attempt.
type During = Box<dyn Fn(&DeliveryJob) -> futures_util::future::BoxFuture<'static, ()> + Send>;

/// A runner answering from a script (then `done`), recording every job, and running
/// `during` (if set) in the middle of each attempt.
#[derive(Default)]
struct Scripted {
    script: Mutex<VecDeque<AttemptResult>>,
    jobs: Mutex<Vec<DeliveryJob>>,
    during: Mutex<Option<During>>,
}

impl Scripted {
    fn answering(results: impl IntoIterator<Item = AttemptResult>) -> Arc<Self> {
        let s = Self::default();
        s.script.lock().unwrap().extend(results);
        Arc::new(s)
    }

    fn jobs(&self) -> Vec<DeliveryJob> {
        self.jobs.lock().unwrap().clone()
    }
}

#[async_trait]
impl ActionRunner for Scripted {
    async fn run(&self, job: &DeliveryJob) -> AttemptResult {
        self.jobs.lock().unwrap().push(job.clone());
        let during = self.during.lock().unwrap().as_ref().map(|f| f(job));
        if let Some(during) = during {
            during.await;
        }
        self.script
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or_else(|| AttemptResult::new(Outcome::Done, Some(200), "HTTP 200"))
    }
}

fn retry() -> AttemptResult {
    AttemptResult::new(Outcome::Retry { after: None }, Some(503), "HTTP 503")
}

fn webhook_actions() -> serde_json::Value {
    json!([{"id": "a1", "kind": "webhook", "config": {"url": "https://hooks.example.org/in"}}])
}

struct Fixture {
    store: Arc<dyn RhypeStore>,
    time: ManualTime,
    runner: Arc<Scripted>,
    worker: DeliveryWorker,
}

fn fixture(runner: Arc<Scripted>) -> Fixture {
    let store = store();
    let time = ManualTime::at(T0);
    let worker = DeliveryWorker::new(Arc::clone(&store), Clock::manual(&time), runner.clone());
    Fixture {
        store,
        time,
        runner,
        worker,
    }
}

async fn only_delivery(store: &dyn RhypeStore, submission: &str) -> DeliveryRecord {
    let mut all = deliveries_of(store, submission).await.unwrap();
    assert_eq!(all.len(), 1);
    all.remove(0)
}

#[tokio::test]
async fn a_pending_delivery_runs_once_with_the_payload_and_ends_done() {
    let f = fixture(Scripted::answering([]));
    let form = form(f.store.as_ref(), Retention::Days(30), webhook_actions()).await;
    let sub = submit(
        f.store.as_ref(),
        &form,
        Verdict::Ok,
        json!({"email": "reader@example.org"}),
        T0,
    )
    .await;
    let report = f.worker.run_due().await.unwrap();
    assert_eq!((report.claimed, report.done), (1, 1));
    // Nothing more is due.
    assert_eq!(f.worker.run_due().await.unwrap(), TickReport::default());

    let jobs = f.runner.jobs();
    assert_eq!(jobs.len(), 1);
    let job = &jobs[0];
    assert_eq!(job.key, format!("{sub}:a1"));
    assert_eq!(job.attempt, 1);
    assert_eq!(job.form_uuid, form.uuid);
    let p = &job.payload;
    assert_eq!(p["type"], "form.submission");
    assert_eq!(p["delivery"], format!("{sub}:a1"));
    assert_eq!(p["attempt"], 1);
    assert_eq!(p["form"], json!({"uuid": form.uuid, "title": "Sign-up"}));
    assert_eq!(p["submission"]["uuid"], sub);
    assert_eq!(p["submission"]["verdict"], "ok");
    assert_eq!(p["submission"]["source_path"], "/contact");
    assert_eq!(p["submission"]["created_at"], "2023-11-14T22:13:20Z");
    assert_eq!(
        p["submission"]["fields"],
        json!([{"name": "email", "label": "Your email", "type": "email"}])
    );
    assert_eq!(
        p["submission"]["values"],
        json!({"email": "reader@example.org"})
    );

    let d = only_delivery(f.store.as_ref(), &sub).await;
    assert_eq!((d.state, d.attempts), (DeliveryState::Done, 1));
    assert_eq!(d.log.len(), 1);
    assert_eq!(d.log[0].outcome, "done");
    assert_eq!(d.log[0].status, Some(200));
}

#[tokio::test]
async fn a_retry_waits_its_backoff_with_jitter_then_runs_again() {
    let f = fixture(Scripted::answering([retry(), retry()]));
    let form = form(f.store.as_ref(), Retention::Days(30), webhook_actions()).await;
    let sub = submit(f.store.as_ref(), &form, Verdict::Ok, json!({}), T0).await;

    assert_eq!(f.worker.run_due().await.unwrap().retried, 1);
    let d = only_delivery(f.store.as_ref(), &sub).await;
    assert_eq!((d.state, d.attempts), (DeliveryState::Pending, 1));
    let wait = d.next_attempt_at - T0;
    assert!((24_000..=36_000).contains(&wait), "30 s ± 20%: {wait}");

    // Not due yet: nothing runs.
    f.time.set(T0 + 23_000);
    assert_eq!(f.worker.run_due().await.unwrap().claimed, 0);

    f.time.set(d.next_attempt_at);
    assert_eq!(f.worker.run_due().await.unwrap().retried, 1);
    let d = only_delivery(f.store.as_ref(), &sub).await;
    let wait = d.next_attempt_at - Clock::manual(&f.time).now_millis();
    assert!((96_000..=144_000).contains(&wait), "2 min ± 20%: {wait}");
    assert_eq!(f.runner.jobs()[1].attempt, 2);
    assert_eq!(f.runner.jobs()[1].payload["attempt"], 2);

    f.time.set(d.next_attempt_at);
    assert_eq!(f.worker.run_due().await.unwrap().done, 1);
    let d = only_delivery(f.store.as_ref(), &sub).await;
    assert_eq!((d.state, d.attempts), (DeliveryState::Done, 3));
    let outcomes: Vec<_> = d.log.iter().map(|e| e.outcome.as_str()).collect();
    assert_eq!(outcomes, ["retry", "retry", "done"]);
}

#[tokio::test]
async fn out_of_attempts_is_dead_and_the_log_keeps_the_last_ten() {
    let f = fixture(Scripted::answering(std::iter::repeat_n(retry(), 20)));
    let form = form(f.store.as_ref(), Retention::Days(30), webhook_actions()).await;
    let sub = submit(f.store.as_ref(), &form, Verdict::Ok, json!({}), T0).await;
    for _ in 0..MAX_ATTEMPTS {
        let d = only_delivery(f.store.as_ref(), &sub).await;
        f.time.set(d.next_attempt_at);
        assert_eq!(f.worker.run_due().await.unwrap().claimed, 1);
    }
    let d = only_delivery(f.store.as_ref(), &sub).await;
    assert_eq!((d.state, d.attempts), (DeliveryState::Dead, MAX_ATTEMPTS));
    assert_eq!(f.runner.jobs().len(), MAX_ATTEMPTS as usize);
    assert_eq!(d.log.len(), (MAX_ATTEMPTS as usize).min(LOG_KEEP));
    // Dead is final: the worker never picks it up again.
    f.time.set(T0 + 365 * 24 * 3_600_000);
    assert_eq!(f.worker.run_due().await.unwrap().claimed, 0);
    // The whole schedule spans about 3½ days (jitter aside).
    let total: std::time::Duration = BACKOFF.iter().sum();
    assert_eq!(
        total.as_secs(),
        30 + 120 + 600 + 3_600 + 6 * 3_600 + 3 * 86_400
    );
}

#[tokio::test]
async fn a_failed_attempt_is_dead_at_once() {
    let f = fixture(Scripted::answering([AttemptResult::new(
        Outcome::Failed,
        Some(410),
        "HTTP 410",
    )]));
    let form = form(f.store.as_ref(), Retention::Days(30), webhook_actions()).await;
    let sub = submit(f.store.as_ref(), &form, Verdict::Ok, json!({}), T0).await;
    assert_eq!(f.worker.run_due().await.unwrap().dead, 1);
    let d = only_delivery(f.store.as_ref(), &sub).await;
    assert_eq!((d.state, d.attempts), (DeliveryState::Dead, 1));
    assert_eq!(d.log[0].message, "HTTP 410");
}

#[tokio::test]
async fn retry_after_is_honoured_and_capped() {
    let hour = std::time::Duration::from_secs(3_600);
    let week = std::time::Duration::from_secs(7 * 86_400);
    let f = fixture(Scripted::answering([
        AttemptResult::new(Outcome::Retry { after: Some(hour) }, Some(429), "HTTP 429"),
        AttemptResult::new(Outcome::Retry { after: Some(week) }, Some(429), "HTTP 429"),
    ]));
    let form = form(f.store.as_ref(), Retention::Days(30), webhook_actions()).await;
    let sub = submit(f.store.as_ref(), &form, Verdict::Ok, json!({}), T0).await;
    f.worker.run_due().await.unwrap();
    let d = only_delivery(f.store.as_ref(), &sub).await;
    assert_eq!(d.next_attempt_at - T0, 3_600_000);
    f.time.set(d.next_attempt_at);
    f.worker.run_due().await.unwrap();
    let d2 = only_delivery(f.store.as_ref(), &sub).await;
    assert_eq!(
        d2.next_attempt_at - d.next_attempt_at,
        RETRY_AFTER_MAX.as_millis() as i64
    );
}

#[tokio::test]
async fn held_deliveries_wait_for_the_owner_then_run() {
    let f = fixture(Scripted::answering([]));
    let actions = json!([
        {"id": "a1", "kind": "webhook", "config": {"url": "https://x.example/"}},
        {"id": "a2", "kind": "webhook", "on_suspect": true, "config": {"url": "https://y.example/"}}
    ]);
    let form = form(f.store.as_ref(), Retention::Days(30), actions).await;
    let spam = submit(f.store.as_ref(), &form, Verdict::Spam, json!({}), T0).await;
    let suspect = submit(f.store.as_ref(), &form, Verdict::Suspect, json!({}), T0).await;
    // Only the suspect submission's on_suspect action runs.
    assert_eq!(f.worker.run_due().await.unwrap().claimed, 1);
    assert_eq!(f.runner.jobs()[0].key, format!("{suspect}:a2"));

    // Marked not spam: both its deliveries become due.
    assert_eq!(release_held(f.store.as_ref(), &spam, T0).await.unwrap(), 2);
    assert_eq!(release_held(f.store.as_ref(), &spam, T0).await.unwrap(), 0);
    assert_eq!(f.worker.run_due().await.unwrap().done, 2);
    for d in deliveries_of(f.store.as_ref(), &spam).await.unwrap() {
        assert_eq!(d.state, DeliveryState::Done);
    }
}

#[tokio::test]
async fn an_expired_lease_counts_as_an_attempt_and_comes_back() {
    let f = fixture(Scripted::answering([]));
    let form = form(f.store.as_ref(), Retention::Days(30), webhook_actions()).await;
    let sub = submit(f.store.as_ref(), &form, Verdict::Ok, json!({}), T0).await;
    // A worker claimed it and crashed: running, attempt 1, lease ending at T0 + LEASE.
    let d = only_delivery(f.store.as_ref(), &sub).await;
    set(
        f.store.as_ref(),
        &d,
        [
            ("state", Value::String("running".to_owned())),
            ("attempts", Value::U32(1)),
            (
                "lease_until",
                Value::DateTime(T0 + LEASE.as_millis() as i64),
            ),
        ],
    )
    .await;
    // Still leased: nothing happens.
    assert_eq!(f.worker.run_due().await.unwrap(), TickReport::default());

    f.time.set(T0 + LEASE.as_millis() as i64);
    let report = f.worker.run_due().await.unwrap();
    assert_eq!((report.expired, report.retried), (1, 1));
    let d = only_delivery(f.store.as_ref(), &sub).await;
    assert_eq!((d.state, d.attempts), (DeliveryState::Pending, 1));
    assert!(d.log[0].message.contains("did not finish"), "{:?}", d.log);
    f.time.set(d.next_attempt_at);
    assert_eq!(f.worker.run_due().await.unwrap().done, 1);
    assert_eq!(f.runner.jobs()[0].attempt, 2);
}

#[tokio::test]
async fn each_attempt_runs_inside_its_own_lease() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let f = fixture(Scripted::answering([]));
    let form = form(f.store.as_ref(), Retention::Days(30), webhook_actions()).await;
    let total = worker::CONCURRENCY + 2;
    for _ in 0..total {
        submit(f.store.as_ref(), &form, Verdict::Ok, json!({}), T0).await;
    }
    // The first CONCURRENCY attempts hang until the clock is past a lease taken at T0;
    // the rest must still start inside a lease of their own.
    let gate = Arc::new(tokio::sync::Semaphore::new(0));
    let started = Arc::new(AtomicUsize::new(0));
    let checked = Arc::new(AtomicUsize::new(0));
    let outside = Arc::new(Mutex::new(Vec::new()));
    let (store, time) = (Arc::clone(&f.store), f.time.clone());
    let (g, n, c, out) = (
        Arc::clone(&gate),
        Arc::clone(&started),
        Arc::clone(&checked),
        Arc::clone(&outside),
    );
    *f.runner.during.lock().unwrap() = Some(Box::new(move |job| {
        let (store, time, gate, checked, out) = (
            Arc::clone(&store),
            time.clone(),
            Arc::clone(&g),
            Arc::clone(&c),
            Arc::clone(&out),
        );
        let (key, nth) = (job.key.clone(), n.fetch_add(1, Ordering::SeqCst));
        Box::pin(async move {
            let lease_until = delivery(store.as_ref(), &key).await.unwrap().lease_until;
            if lease_until <= Clock::manual(&time).now_millis() {
                out.lock().unwrap().push(key);
            }
            checked.fetch_add(1, Ordering::SeqCst);
            if nth < worker::CONCURRENCY {
                gate.acquire().await.unwrap().forget();
            }
        })
    }));
    let release = async {
        while checked.load(Ordering::SeqCst) < worker::CONCURRENCY {
            tokio::task::yield_now().await;
        }
        f.time.set(T0 + LEASE.as_millis() as i64 + 60_000);
        gate.add_permits(worker::CONCURRENCY);
    };
    let (report, ()) = tokio::join!(f.worker.run_due(), release);
    assert_eq!(report.unwrap().done, total);
    assert!(
        outside.lock().unwrap().is_empty(),
        "ran past its lease: {outside:?}"
    );
}

#[tokio::test]
async fn a_worker_whose_claim_was_taken_over_drops_its_result() {
    let f = fixture(Scripted::answering([]));
    let form = form(f.store.as_ref(), Retention::Days(30), webhook_actions()).await;
    let sub = submit(f.store.as_ref(), &form, Verdict::Ok, json!({}), T0).await;
    // While the attempt runs, its lease expires and another worker reclaims it (attempt 2).
    let store = Arc::clone(&f.store);
    let key = format!("{sub}:a1");
    *f.runner.during.lock().unwrap() = Some(Box::new(move |_| {
        let store = Arc::clone(&store);
        let key = key.clone();
        Box::pin(async move {
            let d = delivery(store.as_ref(), &key).await.unwrap();
            set(store.as_ref(), &d, [("attempts", Value::U32(2))]).await;
        })
    }));
    let report = f.worker.run_due().await.unwrap();
    assert_eq!((report.claimed, report.dropped, report.done), (1, 1, 0));
    let d = only_delivery(f.store.as_ref(), &sub).await;
    assert_eq!((d.state, d.attempts), (DeliveryState::Running, 2));
    assert!(d.log.is_empty(), "the stale attempt wrote nothing");
}

#[tokio::test]
async fn a_submission_deleted_during_an_attempt_drops_the_result() {
    let f = fixture(Scripted::answering([]));
    let form = form(f.store.as_ref(), Retention::Days(30), webhook_actions()).await;
    let sub = submit(f.store.as_ref(), &form, Verdict::Ok, json!({}), T0).await;
    let store = Arc::clone(&f.store);
    let uuid = sub.clone();
    *f.runner.during.lock().unwrap() = Some(Box::new(move |_| {
        let store = Arc::clone(&store);
        let uuid = uuid.clone();
        Box::pin(async move { delete_submission(store.as_ref(), &uuid).await })
    }));
    let report = f.worker.run_due().await.unwrap();
    assert_eq!((report.claimed, report.dropped), (1, 1));
    assert!(
        f.store
            .scan(&TypeName::from(FORM_DELIVERY_TYPE))
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn two_workers_never_run_the_same_delivery() {
    let runner = Scripted::answering([]);
    let f = fixture(runner.clone());
    let other = DeliveryWorker::new(Arc::clone(&f.store), Clock::manual(&f.time), runner.clone());
    let form = form(f.store.as_ref(), Retention::Days(30), webhook_actions()).await;
    for _ in 0..5 {
        submit(f.store.as_ref(), &form, Verdict::Ok, json!({}), T0).await;
    }
    let (a, b) = tokio::join!(f.worker.run_due(), other.run_due());
    let (a, b) = (a.unwrap(), b.unwrap());
    assert_eq!(a.claimed + b.claimed, 5);
    assert_eq!(runner.jobs().len(), 5, "five runs in all");
    let mut keys: Vec<_> = runner.jobs().into_iter().map(|j| j.key).collect();
    keys.sort();
    keys.dedup();
    assert_eq!(keys.len(), 5, "each delivery ran exactly once");
}

#[tokio::test]
async fn a_removed_action_ends_its_deliveries() {
    let f = fixture(Scripted::answering([]));
    let actions = json!([
        {"id": "a1", "kind": "webhook", "config": {"url": "https://x.example/"}},
        {"id": "a2", "kind": "webhook", "config": {"url": "https://y.example/"}}
    ]);
    let form = form(f.store.as_ref(), Retention::Days(30), actions).await;
    let held = submit(f.store.as_ref(), &form, Verdict::Spam, json!({}), T0).await;
    let ended = end_action_deliveries(f.store.as_ref(), form.id, "a1", T0)
        .await
        .unwrap();
    assert_eq!(ended, 1);
    let d = delivery(f.store.as_ref(), &format!("{held}:a1"))
        .await
        .unwrap();
    assert_eq!(d.state, DeliveryState::Dead);
    assert_eq!(d.log[0].message, "action removed");
    assert_eq!(
        delivery(f.store.as_ref(), &format!("{held}:a2"))
            .await
            .unwrap()
            .state,
        DeliveryState::Held
    );

    // A delivery whose action is gone from the form when it runs ends the same way.
    let ok = submit(f.store.as_ref(), &form, Verdict::Ok, json!({}), T0).await;
    f.store
        .update(
            &TypeName::from(ferropress_core::forms::FORM_TYPE),
            form.id,
            FieldMap::from([(
                "actions".to_owned(),
                Value::Json(json!([{"id": "a2", "kind": "webhook", "config": {"url": "https://y.example/"}}])),
            )]),
        )
        .await
        .unwrap();
    f.worker.run_due().await.unwrap();
    let d = delivery(f.store.as_ref(), &format!("{ok}:a1"))
        .await
        .unwrap();
    assert_eq!(
        (d.state, d.log[0].message.as_str()),
        (DeliveryState::Dead, "action removed")
    );
    assert_eq!(
        delivery(f.store.as_ref(), &format!("{ok}:a2"))
            .await
            .unwrap()
            .state,
        DeliveryState::Done
    );
}

#[tokio::test]
async fn retry_resets_a_dead_delivery_and_refuses_any_other() {
    let f = fixture(Scripted::answering([AttemptResult::new(
        Outcome::Failed,
        Some(400),
        "HTTP 400",
    )]));
    let form = form(f.store.as_ref(), Retention::Days(30), webhook_actions()).await;
    let sub = submit(f.store.as_ref(), &form, Verdict::Ok, json!({}), T0).await;
    let key = format!("{sub}:a1");
    assert!(matches!(
        retry_delivery(f.store.as_ref(), &key, T0).await,
        Err(crate::forms::FormError::Invalid(_))
    ));
    f.worker.run_due().await.unwrap();
    assert_eq!(
        super::manage::dead_delivery_count(f.store.as_ref())
            .await
            .unwrap(),
        1
    );
    let d = retry_delivery(f.store.as_ref(), &key, T0 + 5)
        .await
        .unwrap();
    assert_eq!(
        (d.state, d.attempts, d.next_attempt_at),
        (DeliveryState::Pending, 0, T0 + 5)
    );
    f.time.set(T0 + 5);
    assert_eq!(f.worker.run_due().await.unwrap().done, 1);
    assert_eq!(f.runner.jobs()[1].attempt, 1);
    assert_eq!(
        super::manage::dead_delivery_count(f.store.as_ref())
            .await
            .unwrap(),
        0
    );
}

#[tokio::test]
async fn a_plugin_action_without_a_plugin_host_is_retried() {
    let f = fixture(Scripted::answering([]));
    let actions = json!([{"id": "p1", "kind": "plugin:list-sync/subscribe", "config": {}}]);
    let form = form(f.store.as_ref(), Retention::Days(30), actions).await;
    let sub = submit(f.store.as_ref(), &form, Verdict::Ok, json!({}), T0).await;
    assert_eq!(f.worker.run_due().await.unwrap().retried, 1);
    assert!(
        f.runner.jobs().is_empty(),
        "the webhook runner never gets it"
    );
    let d = only_delivery(f.store.as_ref(), &sub).await;
    assert!(d.log[0].message.contains("list-sync"), "{:?}", d.log);

    // With a plugin runner, it goes there.
    let plugins = Scripted::answering([]);
    let worker = DeliveryWorker::new(
        Arc::clone(&f.store),
        Clock::manual(&f.time),
        f.runner.clone(),
    )
    .with_plugin_actions(plugins.clone());
    f.time.set(d.next_attempt_at);
    assert_eq!(worker.run_due().await.unwrap().done, 1);
    assert_eq!(plugins.jobs().len(), 1);
}

#[test]
fn log_entries_are_cut_and_cleaned() {
    let entry = LogEntry::new(T0, "retry", None, &format!("a\nb{}", "x".repeat(900)));
    assert_eq!(entry.message.chars().count(), MESSAGE_MAX);
    assert!(entry.message.starts_with("a b"));
    assert_eq!(entry.at, "2023-11-14T22:13:20Z");
}

async fn set<const N: usize>(
    store: &dyn RhypeStore,
    d: &DeliveryRecord,
    fields: [(&str, Value); N],
) {
    store
        .update(
            &TypeName::from(FORM_DELIVERY_TYPE),
            d.id,
            fields.into_iter().map(|(k, v)| (k.to_owned(), v)).collect(),
        )
        .await
        .unwrap();
}

async fn delete_submission(store: &dyn RhypeStore, uuid: &str) {
    let row = store
        .filter(ferropress_core::query::FilterSpec {
            type_name: TypeName::from(FORM_SUBMISSION_TYPE),
            field: "uuid".to_owned(),
            op: ferropress_core::query::Compare::Eq,
            value: Value::String(uuid.to_owned()),
            limit: Some(1),
        })
        .await
        .unwrap()
        .remove(0);
    store
        .delete(&TypeName::from(FORM_SUBMISSION_TYPE), row.id)
        .await
        .unwrap();
}
