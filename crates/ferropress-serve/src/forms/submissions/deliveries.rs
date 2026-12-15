//! A submission's deliveries, as the inbox shows them (`docs/design/forms.md`, 4.2): one
//! per action, with its state and the log of its attempts. The delivery worker writes
//! them; this only reads.

use ferropress_core::forms::{FORM_DELIVERY_TYPE, FORM_SUBMISSION_TYPE};
use ferropress_core::query::Edge;
use ferropress_core::store::RhypeStore;
use ferropress_core::value::{ObjectId, TypeName, Value};

use crate::forms::FormError;

/// One action's delivery of a submission.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct DeliveryRecord {
    /// `<submission uuid>:<action id>`.
    pub key: String,
    /// The action's id in the form's actions.
    pub action: String,
    /// `webhook`, or `plugin:<plugin id>/<action name>`.
    pub kind: String,
    /// `pending`, `held`, `running`, `done` or `dead`.
    pub state: String,
    pub attempts: u32,
    /// Its last attempts: `{at, outcome, status, message}`.
    pub log: serde_json::Value,
}

/// The deliveries of the submission whose row is `id`, by key.
pub(super) async fn deliveries_of(
    store: &dyn RhypeStore,
    id: ObjectId,
) -> Result<Vec<DeliveryRecord>, FormError> {
    let ids: Vec<ObjectId> = store
        .get_links(&Edge {
            type_name: TypeName::from(FORM_SUBMISSION_TYPE),
            id,
            field: "deliveries".to_owned(),
        })
        .await?
        .into_iter()
        .map(|(id, _)| id)
        .collect();
    let string = |v: Option<&Value>| match v {
        Some(Value::String(s)) => s.clone(),
        _ => String::new(),
    };
    let mut out: Vec<DeliveryRecord> = store
        .get_many(&TypeName::from(FORM_DELIVERY_TYPE), &ids)
        .await?
        .into_iter()
        .map(|row| DeliveryRecord {
            key: string(row.get("key")),
            action: string(row.get("action")),
            kind: string(row.get("kind")),
            state: string(row.get("state")),
            attempts: match row.get("attempts") {
                Some(Value::U32(n)) => *n,
                _ => 0,
            },
            log: match row.get("log") {
                Some(Value::Json(j)) => j.clone(),
                _ => serde_json::json!([]),
            },
        })
        .collect();
    out.sort_by(|a, b| a.key.cmp(&b.key));
    Ok(out)
}
