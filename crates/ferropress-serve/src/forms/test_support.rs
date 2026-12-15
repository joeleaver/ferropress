//! Fixtures for the delivery, webhook and retention tests: a form with actions, and a
//! submission stored the way intake stores one (with its deliveries, in one
//! transaction).

use std::sync::Arc;

use serde_json::json;

use ferropress_core::BlockTree;
use ferropress_core::forms::{
    FORM_DELIVERY_TYPE, FORM_SUBMISSION_TYPE, FORM_TYPE, FormSettings, FormStatus, Retention,
    Verdict, initial_deliveries, parse_actions,
};
use ferropress_core::store::RhypeStore;
use ferropress_core::txn::Transaction;
use ferropress_core::value::{FieldMap, TypeName, Value};
use ferropress_store_embedded::EmbeddedStore;

use super::{FormInput, FormRecord, create_form, get_form, latest_definition};

pub(crate) fn store() -> Arc<dyn RhypeStore> {
    Arc::new(EmbeddedStore::open_in_memory().expect("open in-memory store"))
}

/// A form with an `email` field, keeping submissions for `retention`, whose actions are
/// `actions` (written straight to the row, as the actions service would).
pub(crate) async fn form(
    store: &dyn RhypeStore,
    retention: Retention,
    actions: serde_json::Value,
) -> FormRecord {
    let body = BlockTree::from_json_value(json!({"schema_version": 1, "blocks": [
        {"uid": "f-email", "kind": {"type": "form_field", "name": "email",
            "label": "Your email", "control": {"type": "email"}}},
        {"uid": "go", "kind": {"type": "form_submit", "label": "Send"}}
    ]}))
    .expect("body");
    let input = FormInput {
        title: "Sign-up".to_owned(),
        status: FormStatus::Open,
        body,
        settings: FormSettings {
            retention: Retention::Days(30),
            ..FormSettings::default()
        },
    };
    let created = create_form(store, input, 1).await.expect("create form");
    // Retention and actions go in together: `until_delivered` needs an action.
    let mut settings = created.settings.clone();
    settings.retention = retention;
    store
        .update(
            &TypeName::from(FORM_TYPE),
            created.id,
            FieldMap::from([
                ("actions".to_owned(), Value::Json(actions)),
                (
                    "settings".to_owned(),
                    Value::Json(serde_json::to_value(&settings).unwrap()),
                ),
            ]),
        )
        .await
        .expect("set actions");
    get_form(store, &created.uuid).await.expect("form")
}

/// Store a submission to `form` with `verdict` and `values` at `now`, with one delivery
/// per action, as intake does. Answers its uuid.
pub(crate) async fn submit(
    store: &dyn RhypeStore,
    form: &FormRecord,
    verdict: Verdict,
    values: serde_json::Value,
    now: i64,
) -> String {
    let uuid = uuid::Uuid::now_v7().to_string();
    let definition = latest_definition(store, &form.uuid)
        .await
        .expect("definition");
    let actions = parse_actions(&form.actions).expect("actions");
    let mut txn = Transaction::new();
    let submission = txn.create_row(
        FORM_SUBMISSION_TYPE,
        FieldMap::from([
            ("uuid".to_owned(), Value::String(uuid.clone())),
            ("created_at".to_owned(), Value::DateTime(now)),
            (
                "verdict".to_owned(),
                Value::String(verdict.as_str().to_owned()),
            ),
            ("signals".to_owned(), Value::Json(json!([]))),
            ("read".to_owned(), Value::Bool(false)),
            ("values".to_owned(), Value::Json(values)),
            (
                "source_path".to_owned(),
                Value::String("/contact".to_owned()),
            ),
            ("meta".to_owned(), Value::Json(json!({}))),
        ]),
    );
    txn.link(FORM_SUBMISSION_TYPE, submission, "form", form.id);
    txn.link(
        FORM_SUBMISSION_TYPE,
        submission,
        "definition",
        definition.id,
    );
    for fields in initial_deliveries(&actions, &uuid, verdict, now) {
        let delivery = txn.create_row(FORM_DELIVERY_TYPE, fields);
        txn.link(FORM_DELIVERY_TYPE, delivery, "submission", submission);
    }
    store.transaction(txn).await.expect("store submission");
    uuid
}

/// Whether submission `uuid` is still stored.
pub(crate) async fn exists(store: &dyn RhypeStore, uuid: &str) -> bool {
    !store
        .filter(ferropress_core::query::FilterSpec {
            type_name: TypeName::from(FORM_SUBMISSION_TYPE),
            field: "uuid".to_owned(),
            op: ferropress_core::query::Compare::Eq,
            value: Value::String(uuid.to_owned()),
            limit: Some(1),
        })
        .await
        .expect("filter")
        .is_empty()
}
