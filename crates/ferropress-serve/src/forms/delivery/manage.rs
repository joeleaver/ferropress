//! The owner's side of deliveries: what the inbox, the Actions tab and their MCP tools
//! call (`docs/design/forms.md`, 4.1 and 4.2). Capabilities are the callers' to check
//! (`ManageForms` to mark a submission not spam, `ManageFormActions` for the rest).
//!
//! Every change here is a guarded transaction on the state the row was read in, so it
//! can't overwrite a worker's claim or outcome that committed in between: the loser
//! re-reads and decides again.

use ferropress_core::CoreError;
use ferropress_core::forms::{DeliveryState, FORM_DELIVERY_TYPE, FORM_SUBMISSION_TYPE};
use ferropress_core::query::{Compare, Edge, FilterSpec};
use ferropress_core::store::RhypeStore;
use ferropress_core::txn::{Conflict, Guard, GuardValue, Transaction};
use ferropress_core::value::{FieldMap, Object, TypeName, Value};

use super::{DeliveryRecord, LogEntry};
use crate::forms::FormError;

type Result<T> = std::result::Result<T, FormError>;

/// How many times a change re-reads after losing a race with a worker.
const ATTEMPTS: usize = 5;

/// The deliveries of submission `submission_uuid`, by key.
pub async fn deliveries_of(
    store: &dyn RhypeStore,
    submission_uuid: &str,
) -> Result<Vec<DeliveryRecord>> {
    let Some(submission) = find(store, FORM_SUBMISSION_TYPE, "uuid", submission_uuid).await? else {
        return Err(FormError::NotFound(submission_uuid.to_owned()));
    };
    let ids: Vec<_> = store
        .get_links(&Edge {
            type_name: TypeName::from(FORM_SUBMISSION_TYPE),
            id: submission.id,
            field: "deliveries".to_owned(),
        })
        .await?
        .into_iter()
        .map(|(id, _)| id)
        .collect();
    let mut out = store
        .get_many(&TypeName::from(FORM_DELIVERY_TYPE), &ids)
        .await?
        .iter()
        .map(DeliveryRecord::from_object)
        .collect::<Result<Vec<_>>>()?;
    out.sort_by(|a, b| a.key.cmp(&b.key));
    Ok(out)
}

/// How many deliveries are dead, across every form (for the Forms screen).
pub async fn dead_delivery_count(store: &dyn RhypeStore) -> Result<usize> {
    Ok(in_state(store, DeliveryState::Dead).await?.len())
}

/// Make submission `submission_uuid`'s held deliveries pending and due at once: the owner
/// marked it not spam (or approved a suspect one). Answers how many it released. Call it
/// after the submission's verdict is changed.
pub async fn release_held(
    store: &dyn RhypeStore,
    submission_uuid: &str,
    now: i64,
) -> Result<usize> {
    let mut released = 0;
    for rec in deliveries_of(store, submission_uuid).await? {
        if rec.state != DeliveryState::Held {
            continue;
        }
        let mut txn = Transaction::new();
        txn.update_if(
            FORM_DELIVERY_TYPE,
            rec.id,
            pending_now(now),
            in_state_at(DeliveryState::Held, rec.attempts),
        );
        match store.transaction(txn).await {
            Ok(_) => released += 1,
            // Released or deleted by someone else meanwhile.
            Err(CoreError::Conflict(Conflict::Guard { .. })) => {}
            Err(e) => return Err(e.into()),
        }
    }
    Ok(released)
}

/// Set dead delivery `key` back to pending, due at once, with its attempts reset (the
/// owner's **Retry**). Refused unless it is dead.
pub async fn retry_delivery(store: &dyn RhypeStore, key: &str, now: i64) -> Result<DeliveryRecord> {
    for _ in 0..ATTEMPTS {
        let rec = delivery(store, key).await?;
        if rec.state != DeliveryState::Dead {
            return Err(FormError::Invalid(format!(
                "only a dead delivery can be retried; this one is {}",
                rec.state.as_str()
            )));
        }
        let mut patch = pending_now(now);
        patch.insert("attempts".to_owned(), Value::U32(0));
        let mut txn = Transaction::new();
        txn.update_if(
            FORM_DELIVERY_TYPE,
            rec.id,
            patch,
            in_state_at(DeliveryState::Dead, rec.attempts),
        );
        match store.transaction(txn).await {
            Ok(_) => return delivery(store, key).await,
            Err(CoreError::Conflict(Conflict::Guard { .. })) => continue,
            Err(e) => return Err(e.into()),
        }
    }
    Err(FormError::Store(CoreError::Unavailable(format!(
        "delivery {key} kept changing; try again"
    ))))
}

/// End every pending and held delivery of action `action_id` of the form with id
/// `form_id`: the Administrator removed the action. Each goes dead with the message
/// "action removed". A delivery running now finishes its attempt; its next one (if any)
/// finds the action gone and ends the same way. Answers how many it ended.
pub async fn end_action_deliveries(
    store: &dyn RhypeStore,
    form_id: ferropress_core::value::ObjectId,
    action_id: &str,
    now: i64,
) -> Result<usize> {
    let mut ended = 0;
    for state in [DeliveryState::Pending, DeliveryState::Held] {
        for rec in in_state(store, state).await? {
            if rec.action != action_id || !of_form(store, &rec, form_id).await? {
                continue;
            }
            let entry = LogEntry::new(now, "failed", None, "action removed");
            let mut txn = Transaction::new();
            txn.update_if(
                FORM_DELIVERY_TYPE,
                rec.id,
                FieldMap::from([
                    (
                        "state".to_owned(),
                        Value::String(DeliveryState::Dead.as_str().to_owned()),
                    ),
                    ("log".to_owned(), Value::Json(rec.log_with(entry))),
                    ("updated_at".to_owned(), Value::DateTime(now)),
                ]),
                in_state_at(state, rec.attempts),
            );
            match store.transaction(txn).await {
                Ok(_) => ended += 1,
                // A worker claimed it meanwhile: its attempt finds the action gone.
                Err(CoreError::Conflict(Conflict::Guard { .. })) => {}
                Err(e) => return Err(e.into()),
            }
        }
    }
    Ok(ended)
}

/// Whether `rec` belongs to a submission of the form with id `form_id`.
async fn of_form(
    store: &dyn RhypeStore,
    rec: &DeliveryRecord,
    form_id: ferropress_core::value::ObjectId,
) -> Result<bool> {
    let link = |type_name: &str, id, field: &str| Edge {
        type_name: TypeName::from(type_name),
        id,
        field: field.to_owned(),
    };
    let Some((submission, _)) = store
        .get_links(&link(FORM_DELIVERY_TYPE, rec.id, "submission"))
        .await?
        .into_iter()
        .next()
    else {
        return Ok(false);
    };
    Ok(store
        .get_links(&link(FORM_SUBMISSION_TYPE, submission, "form"))
        .await?
        .iter()
        .any(|(id, _)| *id == form_id))
}

/// The delivery `key`.
pub async fn delivery(store: &dyn RhypeStore, key: &str) -> Result<DeliveryRecord> {
    match find(store, FORM_DELIVERY_TYPE, "key", key).await? {
        Some(row) => DeliveryRecord::from_object(&row),
        None => Err(FormError::NotFound(key.to_owned())),
    }
}

fn pending_now(now: i64) -> FieldMap {
    FieldMap::from([
        (
            "state".to_owned(),
            Value::String(DeliveryState::Pending.as_str().to_owned()),
        ),
        ("next_attempt_at".to_owned(), Value::DateTime(now)),
        ("updated_at".to_owned(), Value::DateTime(now)),
    ])
}

fn in_state_at(state: DeliveryState, attempts: u32) -> Guard {
    Guard::field_eq("state", GuardValue::String(state.as_str().to_owned()))
        .and_eq("attempts", GuardValue::U32(attempts))
}

pub(super) async fn in_state(
    store: &dyn RhypeStore,
    state: DeliveryState,
) -> Result<Vec<DeliveryRecord>> {
    store
        .filter(FilterSpec {
            type_name: TypeName::from(FORM_DELIVERY_TYPE),
            field: "state".to_owned(),
            op: Compare::Eq,
            value: Value::String(state.as_str().to_owned()),
            limit: None,
        })
        .await?
        .iter()
        .map(DeliveryRecord::from_object)
        .collect()
}

async fn find(
    store: &dyn RhypeStore,
    type_name: &str,
    field: &str,
    value: &str,
) -> Result<Option<Object>> {
    Ok(store
        .filter(FilterSpec {
            type_name: TypeName::from(type_name),
            field: field.to_owned(),
            op: Compare::Eq,
            value: Value::String(value.to_owned()),
            limit: Some(1),
        })
        .await?
        .into_iter()
        .next())
}
