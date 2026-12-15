//! The inbox against an embedded store.

use std::sync::Arc;

use serde_json::json;

use ferropress_core::BlockTree;
use ferropress_core::forms::{FORM_DELIVERY_TYPE, FormSettings, FormStatus, Retention};
use ferropress_core::store::RhypeStore;
use ferropress_core::value::{TypeName, Value};
use ferropress_store_embedded::EmbeddedStore;

use super::*;
use crate::forms::{FormError, FormInput, create_form, duplicate_form, get_form, save_form};

fn store() -> Arc<dyn RhypeStore> {
    Arc::new(EmbeddedStore::open_in_memory().expect("open in-memory store"))
}

fn field(name: &str, label: &str, control: serde_json::Value) -> serde_json::Value {
    json!({"uid": format!("f-{name}"), "kind": {
        "type": "form_field", "name": name, "label": label, "control": control
    }})
}

fn body(fields: Vec<serde_json::Value>) -> BlockTree {
    let mut blocks = fields;
    blocks.push(json!({"uid": "go", "kind": {"type": "form_submit", "label": "Send"}}));
    BlockTree::from_json_value(json!({"schema_version": 1, "blocks": blocks})).expect("body")
}

fn contact() -> FormInput {
    FormInput {
        title: "Contact".to_owned(),
        status: FormStatus::Open,
        body: body(vec![
            field("email", "Your email", json!({"type": "email"})),
            field("message", "Message", json!({"type": "textarea"})),
        ]),
        settings: FormSettings::default(),
    }
}

fn all_of(form: &str) -> SubmissionQuery {
    SubmissionQuery {
        filter: SubmissionFilter {
            form: Some(form.to_owned()),
            ..SubmissionFilter::default()
        },
        contains: None,
    }
}

async fn seed(store: &dyn RhypeStore, form: &str, email: &str, at: i64) -> SubmissionRecord {
    seed_submission(
        store,
        form,
        SeedSubmission::new(json!({"email": email, "message": "Hi"}), at),
    )
    .await
    .unwrap()
}

fn emails(page: &SubmissionPage) -> Vec<String> {
    page.items
        .iter()
        .map(|s| s.values["email"].as_str().unwrap().to_owned())
        .collect()
}

#[tokio::test]
async fn lists_newest_first_a_page_at_a_time() {
    let store = store();
    let form = create_form(store.as_ref(), contact(), 1).await.unwrap();
    for (i, who) in ["a@x.org", "b@x.org", "c@x.org"].iter().enumerate() {
        seed(store.as_ref(), &form.uuid, who, 10 + i as i64).await;
    }
    let query = all_of(&form.uuid);
    let first = list_submissions(store.as_ref(), &query, None, 2)
        .await
        .unwrap();
    assert_eq!(emails(&first), ["c@x.org", "b@x.org"]);
    assert_eq!(first.items[0].form_uuid, form.uuid);
    assert_eq!(first.items[0].definition_version, 1);
    let cursor = first.next_cursor.expect("a second page");
    let second = list_submissions(store.as_ref(), &query, Some(&cursor), 2)
        .await
        .unwrap();
    assert_eq!(emails(&second), ["a@x.org"]);
    assert_eq!(second.next_cursor, None);
    assert!(matches!(
        list_submissions(store.as_ref(), &query, Some("nope"), 2).await,
        Err(FormError::Invalid(_))
    ));
    assert!(matches!(
        list_submissions(store.as_ref(), &query, None, 0).await,
        Err(FormError::Invalid(_))
    ));
}

#[tokio::test]
async fn filters_by_verdict_read_date_and_value_across_forms() {
    let store = store();
    let one = create_form(store.as_ref(), contact(), 1).await.unwrap();
    let two = create_form(store.as_ref(), contact(), 2).await.unwrap();
    seed(store.as_ref(), &one.uuid, "Ann@Example.org", 100).await;
    seed(store.as_ref(), &two.uuid, "ann@example.org", 200).await;
    let mut spam = SeedSubmission::new(json!({"email": "bot@spam.test", "message": "x"}), 300);
    spam.verdict = Verdict::Spam;
    spam.read = true;
    seed_submission(store.as_ref(), &two.uuid, spam)
        .await
        .unwrap();

    let find = SubmissionQuery {
        filter: SubmissionFilter::default(),
        contains: Some("  ANN@example.ORG ".to_owned()),
    };
    let found = list_submissions(store.as_ref(), &find, None, 50)
        .await
        .unwrap();
    assert_eq!(found.items.len(), 2, "both forms, any case");
    assert_eq!(found.items[0].form_uuid, two.uuid);

    let only = |filter: SubmissionFilter| SubmissionQuery {
        filter,
        contains: None,
    };
    let spam_only = only(SubmissionFilter {
        verdict: Some(Verdict::Spam),
        ..Default::default()
    });
    let page = list_submissions(store.as_ref(), &spam_only, None, 50)
        .await
        .unwrap();
    assert_eq!(emails(&page), ["bot@spam.test"]);
    let unread = only(SubmissionFilter {
        read: Some(false),
        ..Default::default()
    });
    assert_eq!(
        list_submissions(store.as_ref(), &unread, None, 50)
            .await
            .unwrap()
            .items
            .len(),
        2
    );
    let window = only(SubmissionFilter {
        from: Some(100),
        to: Some(300),
        ..Default::default()
    });
    assert_eq!(
        list_submissions(store.as_ref(), &window, None, 50)
            .await
            .unwrap()
            .items
            .len(),
        2
    );

    let blank = SubmissionQuery {
        filter: SubmissionFilter::default(),
        contains: Some("   ".to_owned()),
    };
    assert!(matches!(
        list_submissions(store.as_ref(), &blank, None, 50).await,
        Err(FormError::Invalid(_))
    ));
    let counts = submission_counts(store.as_ref(), &two.uuid).await.unwrap();
    assert_eq!(
        counts,
        SubmissionCounts {
            total: 2,
            unread: 1,
            suspect: 0,
            spam: 1
        }
    );
}

#[tokio::test]
async fn a_submission_reads_with_its_own_definition_and_columns_keep_earlier_fields() {
    let store = store();
    let form = create_form(store.as_ref(), contact(), 1).await.unwrap();
    let old = seed(store.as_ref(), &form.uuid, "a@x.org", 10).await;
    // Version 2: the message field goes, a name field arrives, email is relabelled.
    let mut input = contact();
    input.body = body(vec![
        field("name", "Name", json!({"type": "text"})),
        field("email", "Email address", json!({"type": "email"})),
    ]);
    save_form(store.as_ref(), &form.uuid, form.rev, input, 2)
        .await
        .unwrap();

    let SubmissionDetail {
        record, definition, ..
    } = get_submission(store.as_ref(), &old.uuid).await.unwrap();
    assert_eq!(record.definition_version, 1);
    assert_eq!(definition.fields[0].label, "Your email");

    let columns = form_columns(store.as_ref(), &form.uuid).await.unwrap();
    let got: Vec<_> = columns
        .iter()
        .map(|c| (c.name.as_str(), c.label.as_str(), c.earlier))
        .collect();
    assert_eq!(
        got,
        [
            ("name", "Name", false),
            ("email", "Email address", false),
            ("message", "Message", true)
        ]
    );
    assert!(matches!(
        get_submission(store.as_ref(), "missing").await,
        Err(FormError::NotFound(_))
    ));
}

#[tokio::test]
async fn marks_read_and_spam_and_not_spam_releases_held_deliveries() {
    let store = store();
    let form = create_form(store.as_ref(), contact(), 1).await.unwrap();
    let mut held = SeedSubmission::new(json!({"email": "a@x.org", "message": "Hi"}), 10);
    held.verdict = Verdict::Suspect;
    held.held_deliveries = 2;
    let s = seed_submission(store.as_ref(), &form.uuid, held)
        .await
        .unwrap();
    let ids = vec![s.uuid.clone()];

    assert_eq!(
        mark_submissions(store.as_ref(), &ids, Mark::Read, 20)
            .await
            .unwrap(),
        1
    );
    assert_eq!(
        mark_submissions(store.as_ref(), &ids, Mark::Read, 20)
            .await
            .unwrap(),
        0
    );
    assert!(
        get_submission(store.as_ref(), &s.uuid)
            .await
            .unwrap()
            .record
            .read
    );
    mark_submissions(store.as_ref(), &ids, Mark::Spam, 30)
        .await
        .unwrap();
    assert_eq!(
        get_submission(store.as_ref(), &s.uuid)
            .await
            .unwrap()
            .record
            .verdict,
        Verdict::Spam
    );
    mark_submissions(store.as_ref(), &ids, Mark::NotSpam, 40)
        .await
        .unwrap();
    assert_eq!(
        get_submission(store.as_ref(), &s.uuid)
            .await
            .unwrap()
            .record
            .verdict,
        Verdict::Ok
    );
    let deliveries = store
        .scan(&TypeName::from(FORM_DELIVERY_TYPE))
        .await
        .unwrap();
    assert_eq!(deliveries.len(), 2);
    let shown = get_submission(store.as_ref(), &s.uuid)
        .await
        .unwrap()
        .deliveries;
    assert_eq!(shown.len(), 2);
    assert_eq!(shown[0].key, format!("{}:a1", s.uuid));
    assert_eq!(shown[0].state, "pending");
    for d in &deliveries {
        assert_eq!(d.get("state"), Some(&Value::String("pending".to_owned())));
        assert_eq!(d.get("next_attempt_at"), Some(&Value::DateTime(40)));
    }
    // All or none: one unknown uuid refuses the call.
    let with_unknown = vec![s.uuid.clone(), "missing".to_owned()];
    assert!(matches!(
        mark_submissions(store.as_ref(), &with_unknown, Mark::Unread, 50).await,
        Err(FormError::NotFound(_))
    ));
    assert!(
        get_submission(store.as_ref(), &s.uuid)
            .await
            .unwrap()
            .record
            .read
    );
}

#[tokio::test]
async fn deletes_by_id_and_by_query_with_their_deliveries() {
    let store = store();
    let form = create_form(store.as_ref(), contact(), 1).await.unwrap();
    let mut first = SeedSubmission::new(json!({"email": "a@x.org", "message": "Hi"}), 10);
    first.held_deliveries = 1;
    let a = seed_submission(store.as_ref(), &form.uuid, first)
        .await
        .unwrap();
    seed(store.as_ref(), &form.uuid, "b@x.org", 20).await;
    seed(store.as_ref(), &form.uuid, "c@y.org", 30).await;

    assert_eq!(
        delete_submissions(store.as_ref(), std::slice::from_ref(&a.uuid))
            .await
            .unwrap(),
        1
    );
    let deliveries = store
        .scan(&TypeName::from(FORM_DELIVERY_TYPE))
        .await
        .unwrap();
    assert!(deliveries.is_empty(), "deliveries go with their submission");

    let query = SubmissionQuery {
        filter: SubmissionFilter::default(),
        contains: Some("x.org".to_owned()),
    };
    assert_eq!(delete_matching(store.as_ref(), &query).await.unwrap(), 1);
    let left = list_submissions(store.as_ref(), &all_of(&form.uuid), None, 50)
        .await
        .unwrap();
    assert_eq!(emails(&left), ["c@y.org"]);
}

#[tokio::test]
async fn csv_export_uses_the_forms_columns_and_defuses_formulas() {
    let store = store();
    let form = create_form(store.as_ref(), contact(), 1).await.unwrap();
    seed_submission(
        store.as_ref(),
        &form.uuid,
        SeedSubmission::new(
            json!({"email": "a@x.org", "message": "=HYPERLINK(\"x\")"}),
            0,
        ),
    )
    .await
    .unwrap();
    seed(store.as_ref(), &form.uuid, "b@x.org", 1_000).await;

    let query = all_of(&form.uuid);
    let page = export_submissions(store.as_ref(), &query, ExportFormat::Csv, None, Some(1))
        .await
        .unwrap();
    let lines: Vec<&str> = page.content.split("\r\n").collect();
    assert_eq!(
        lines[0],
        r#""Submitted","Verdict","Read","Source","Your email","Message""#
    );
    assert_eq!(
        lines[1],
        r#""1970-01-01T00:00:01Z","ok","no","/contact","b@x.org","Hi""#
    );
    let next = page.next_cursor.expect("a second page");
    let rest = export_submissions(
        store.as_ref(),
        &query,
        ExportFormat::Csv,
        Some(&next),
        Some(1),
    )
    .await
    .unwrap();
    assert!(
        !rest.content.contains("Submitted"),
        "no header after the first page"
    );
    assert!(
        rest.content.contains(r#""'=HYPERLINK(""x"")""#),
        "{}",
        rest.content
    );

    let all = SubmissionQuery::default();
    assert!(matches!(
        export_submissions(store.as_ref(), &all, ExportFormat::Csv, None, None).await,
        Err(FormError::Invalid(_))
    ));
    let json = export_submissions(store.as_ref(), &all, ExportFormat::Json, None, None)
        .await
        .unwrap();
    let parsed: serde_json::Value = serde_json::from_str(&json.content).unwrap();
    assert_eq!(parsed.as_array().unwrap().len(), 2);
    assert_eq!(parsed[0]["fields"][0]["label"], "Your email");
    assert_eq!(parsed[0]["form"], form.uuid);
}

#[tokio::test]
async fn duplicate_copies_body_and_settings_but_no_actions_or_submissions() {
    let store = store();
    let mut input = contact();
    input.settings.success_message = "Got it".to_owned();
    let form = create_form(store.as_ref(), input, 1).await.unwrap();
    seed(store.as_ref(), &form.uuid, "a@x.org", 10).await;
    let copy = duplicate_form(store.as_ref(), &form.uuid, None, 2)
        .await
        .unwrap();
    assert_ne!(copy.uuid, form.uuid);
    assert_eq!(copy.title, "Contact (copy)");
    assert_eq!(copy.body, form.body);
    assert_eq!(copy.settings.success_message, "Got it");
    assert_eq!(copy.actions, json!([]));
    assert_eq!(
        submission_counts(store.as_ref(), &copy.uuid)
            .await
            .unwrap()
            .total,
        0
    );
    let named = duplicate_form(store.as_ref(), &form.uuid, Some("Other".to_owned()), 3)
        .await
        .unwrap();
    assert_eq!(named.title, "Other");
    assert_eq!(
        get_form(store.as_ref(), &form.uuid).await.unwrap().rev,
        form.rev
    );
    assert_eq!(Retention::default(), copy.settings.retention);
}
