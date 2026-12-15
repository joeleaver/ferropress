//! The retention sweep against an embedded store.

use serde_json::json;

use ferropress_core::forms::{DeliveryState, FORM_DELIVERY_TYPE, Retention, Verdict};
use ferropress_core::store::RhypeStore;
use ferropress_core::value::{TypeName, Value};

use super::*;
use crate::forms::delivery::manage::{deliveries_of, delivery};
use crate::forms::test_support::{exists, form, store, submit};

const T0: i64 = 1_700_000_000_000;
const DAY: i64 = DAY_MS;

fn one_webhook() -> serde_json::Value {
    json!([{"id": "a1", "kind": "webhook", "config": {"url": "https://x.example/"}}])
}

async fn set_state(store: &dyn RhypeStore, key: &str, state: DeliveryState, at: i64) {
    let d = delivery(store, key).await.unwrap();
    store
        .update(
            &TypeName::from(FORM_DELIVERY_TYPE),
            d.id,
            [
                ("state".to_owned(), Value::String(state.as_str().to_owned())),
                ("updated_at".to_owned(), Value::DateTime(at)),
            ]
            .into_iter()
            .collect(),
        )
        .await
        .unwrap();
}

#[tokio::test]
async fn days_retention_deletes_after_n_days_with_the_deliveries() {
    let store = store();
    let form = form(store.as_ref(), Retention::Days(180), one_webhook()).await;
    let old = submit(store.as_ref(), &form, Verdict::Ok, json!({}), T0).await;
    let young = submit(store.as_ref(), &form, Verdict::Ok, json!({}), T0 + DAY).await;
    set_state(
        store.as_ref(),
        &format!("{old}:a1"),
        DeliveryState::Done,
        T0,
    )
    .await;
    set_state(
        store.as_ref(),
        &format!("{young}:a1"),
        DeliveryState::Done,
        T0,
    )
    .await;

    let report = sweep(store.as_ref(), T0 + 180 * DAY - 1).await.unwrap();
    assert_eq!(report, SweepReport::default());
    let report = sweep(store.as_ref(), T0 + 180 * DAY).await.unwrap();
    assert_eq!(report.deleted, 1);
    assert!(!exists(store.as_ref(), &old).await);
    assert!(exists(store.as_ref(), &young).await);
    // Its delivery went with it.
    let left = store
        .scan(&TypeName::from(FORM_DELIVERY_TYPE))
        .await
        .unwrap();
    assert_eq!(left.len(), 1);
}

#[tokio::test]
async fn the_default_is_180_days() {
    assert_eq!(
        ferropress_core::forms::FormSettings::default().retention,
        Retention::Days(180)
    );
}

#[tokio::test]
async fn forever_keeps_everything_but_spam_which_goes_after_7_days() {
    let store = store();
    let form = form(store.as_ref(), Retention::Forever, json!([])).await;
    let kept = submit(store.as_ref(), &form, Verdict::Ok, json!({}), T0).await;
    let suspect = submit(store.as_ref(), &form, Verdict::Suspect, json!({}), T0).await;
    let spam = submit(store.as_ref(), &form, Verdict::Spam, json!({}), T0).await;
    sweep(store.as_ref(), T0 + 7 * DAY - 1).await.unwrap();
    assert!(exists(store.as_ref(), &spam).await);
    let report = sweep(store.as_ref(), T0 + 7 * DAY).await.unwrap();
    assert_eq!(report.deleted, 1);
    assert!(!exists(store.as_ref(), &spam).await);
    let report = sweep(store.as_ref(), T0 + 3_650 * DAY).await.unwrap();
    assert_eq!(report.deleted, 0);
    assert!(exists(store.as_ref(), &kept).await);
    assert!(exists(store.as_ref(), &suspect).await);
}

#[tokio::test]
async fn spam_goes_after_7_days_even_under_a_longer_rule() {
    let store = store();
    let form = form(store.as_ref(), Retention::Days(365), one_webhook()).await;
    let spam = submit(store.as_ref(), &form, Verdict::Spam, json!({}), T0).await;
    // Its delivery is held, which never blocks the sweep.
    assert_eq!(
        deliveries_of(store.as_ref(), &spam).await.unwrap()[0].state,
        DeliveryState::Held
    );
    assert_eq!(
        sweep(store.as_ref(), T0 + 7 * DAY).await.unwrap().deleted,
        1
    );
}

#[tokio::test]
async fn a_delivery_still_in_flight_holds_the_submission_back() {
    let store = store();
    let form = form(store.as_ref(), Retention::Days(1), one_webhook()).await;
    let sub = submit(store.as_ref(), &form, Verdict::Ok, json!({}), T0).await;
    // Pending (retrying): kept, however old.
    let report = sweep(store.as_ref(), T0 + 2 * DAY).await.unwrap();
    assert_eq!((report.deleted, report.waiting_on_delivery), (0, 1));
    set_state(
        store.as_ref(),
        &format!("{sub}:a1"),
        DeliveryState::Running,
        T0,
    )
    .await;
    assert_eq!(
        sweep(store.as_ref(), T0 + 2 * DAY)
            .await
            .unwrap()
            .waiting_on_delivery,
        1
    );
    assert!(exists(store.as_ref(), &sub).await);
    // Once it ends (dead here), the next sweep deletes it.
    set_state(
        store.as_ref(),
        &format!("{sub}:a1"),
        DeliveryState::Dead,
        T0,
    )
    .await;
    assert_eq!(
        sweep(store.as_ref(), T0 + 2 * DAY).await.unwrap().deleted,
        1
    );
}

#[tokio::test]
async fn until_delivered_waits_for_every_delivery() {
    let store = store();
    let actions = json!([
        {"id": "a1", "kind": "webhook", "config": {"url": "https://x.example/"}},
        {"id": "a2", "kind": "webhook", "config": {"url": "https://y.example/"}}
    ]);
    let form = form(store.as_ref(), Retention::UntilDelivered, actions).await;
    let sub = submit(store.as_ref(), &form, Verdict::Ok, json!({}), T0).await;
    set_state(
        store.as_ref(),
        &format!("{sub}:a1"),
        DeliveryState::Done,
        T0,
    )
    .await;
    assert_eq!(sweep(store.as_ref(), T0 + 1).await.unwrap().deleted, 0);
    set_state(
        store.as_ref(),
        &format!("{sub}:a2"),
        DeliveryState::Done,
        T0,
    )
    .await;
    // Delivered: deleted at once, young as it is.
    assert_eq!(sweep(store.as_ref(), T0 + 1).await.unwrap().deleted, 1);
    assert!(!exists(store.as_ref(), &sub).await);
}

#[tokio::test]
async fn until_delivered_keeps_a_dead_delivery_30_days_and_a_held_one_180() {
    let store = store();
    let form = form(store.as_ref(), Retention::UntilDelivered, one_webhook()).await;
    let dead = submit(store.as_ref(), &form, Verdict::Ok, json!({}), T0).await;
    set_state(
        store.as_ref(),
        &format!("{dead}:a1"),
        DeliveryState::Dead,
        T0 + 5 * DAY,
    )
    .await;
    let held = submit(store.as_ref(), &form, Verdict::Suspect, json!({}), T0).await;

    sweep(store.as_ref(), T0 + 35 * DAY - 1).await.unwrap();
    assert!(
        exists(store.as_ref(), &dead).await,
        "30 days after it died, not after submission"
    );
    sweep(store.as_ref(), T0 + 35 * DAY).await.unwrap();
    assert!(!exists(store.as_ref(), &dead).await);

    sweep(store.as_ref(), T0 + 180 * DAY - 1).await.unwrap();
    assert!(exists(store.as_ref(), &held).await);
    sweep(store.as_ref(), T0 + 180 * DAY).await.unwrap();
    assert!(!exists(store.as_ref(), &held).await);
}

#[tokio::test]
async fn shortening_retention_applies_at_the_next_sweep() {
    let store = store();
    let long = form(store.as_ref(), Retention::Days(365), json!([])).await;
    let sub = submit(store.as_ref(), &long, Verdict::Ok, json!({}), T0).await;
    assert_eq!(
        sweep(store.as_ref(), T0 + 40 * DAY).await.unwrap().deleted,
        0
    );
    let mut settings = long.settings.clone();
    settings.retention = Retention::Days(30);
    store
        .update(
            &TypeName::from(ferropress_core::forms::FORM_TYPE),
            long.id,
            [(
                "settings".to_owned(),
                Value::Json(serde_json::to_value(&settings).unwrap()),
            )]
            .into_iter()
            .collect(),
        )
        .await
        .unwrap();
    assert_eq!(
        sweep(store.as_ref(), T0 + 40 * DAY).await.unwrap().deleted,
        1
    );
    assert!(!exists(store.as_ref(), &sub).await);
}
