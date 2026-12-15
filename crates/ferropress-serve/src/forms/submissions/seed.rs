//! Writing a submission straight to the store, for tests (here and in
//! `ferropress-http`) and for seeding a demo store. Intake is what writes submissions on
//! a running site; this skips every check it makes, so it never runs outside tests.

use ferropress_core::forms::{FORM_DELIVERY_TYPE, FORM_SUBMISSION_TYPE};
use ferropress_core::store::RhypeStore;
use ferropress_core::txn::Transaction;
use ferropress_core::value::{FieldMap, Value};

use super::{SubmissionRecord, Verdict};
use crate::forms::{FormError, latest_definition};

/// A submission to write.
#[derive(Debug, Clone)]
pub struct SeedSubmission {
    pub values: serde_json::Value,
    pub verdict: Verdict,
    pub signals: Vec<String>,
    pub read: bool,
    pub source_path: String,
    /// Epoch milliseconds.
    pub created_at: i64,
    /// How many `held` deliveries to write with it (action ids `a1`, `a2`, …).
    pub held_deliveries: usize,
}

impl SeedSubmission {
    /// An unread, `ok` submission of `values` at `created_at`.
    pub fn new(values: serde_json::Value, created_at: i64) -> Self {
        Self {
            values,
            verdict: Verdict::Ok,
            signals: Vec::new(),
            read: false,
            source_path: "/contact".to_owned(),
            created_at,
            held_deliveries: 0,
        }
    }
}

/// Write `seed` as a submission to form `form_uuid`, against its latest definition.
pub async fn seed_submission(
    store: &dyn RhypeStore,
    form_uuid: &str,
    seed: SeedSubmission,
) -> Result<SubmissionRecord, FormError> {
    let form = crate::forms::get_form(store, form_uuid).await?;
    let definition = latest_definition(store, form_uuid).await?;
    let uuid = uuid::Uuid::now_v7().to_string();
    let mut txn = Transaction::new();
    let row = txn.create_row(
        FORM_SUBMISSION_TYPE,
        FieldMap::from([
            ("uuid".to_owned(), Value::String(uuid.clone())),
            ("created_at".to_owned(), Value::DateTime(seed.created_at)),
            (
                "verdict".to_owned(),
                Value::String(seed.verdict.as_str().to_owned()),
            ),
            (
                "signals".to_owned(),
                Value::Json(serde_json::json!(seed.signals)),
            ),
            ("read".to_owned(), Value::Bool(seed.read)),
            ("values".to_owned(), Value::Json(seed.values)),
            ("source_path".to_owned(), Value::String(seed.source_path)),
            ("meta".to_owned(), Value::Json(serde_json::json!({}))),
        ]),
    );
    txn.link(FORM_SUBMISSION_TYPE, row, "form", form.id);
    txn.link(FORM_SUBMISSION_TYPE, row, "definition", definition.id);
    for i in 1..=seed.held_deliveries {
        let delivery = txn.create_row(
            FORM_DELIVERY_TYPE,
            FieldMap::from([
                ("key".to_owned(), Value::String(format!("{uuid}:a{i}"))),
                ("action".to_owned(), Value::String(format!("a{i}"))),
                ("kind".to_owned(), Value::String("webhook".to_owned())),
                ("state".to_owned(), Value::String("held".to_owned())),
                ("attempts".to_owned(), Value::U32(0)),
                (
                    "next_attempt_at".to_owned(),
                    Value::DateTime(seed.created_at),
                ),
                ("log".to_owned(), Value::Json(serde_json::json!([]))),
                ("updated_at".to_owned(), Value::DateTime(seed.created_at)),
            ]),
        );
        txn.link(FORM_DELIVERY_TYPE, delivery, "submission", row);
    }
    store.transaction(txn).await?;
    Ok(super::get_submission(store, &uuid).await?.record)
}
