//! Taking a post, against an embedded store.

use std::sync::Arc;

use serde_json::json;

use ferropress_auth::SigningKey;
use ferropress_auth::form_keys::{TICKET_TTL_MS, mint_ticket};
use ferropress_core::BlockTree;
use ferropress_core::forms::{
    DeliveryState, FORM_SUBMISSION_TYPE, PostedForm, Retention, Verdict, honeypot_name,
};
use ferropress_core::query::Edge;
use ferropress_core::store::RhypeStore;
use ferropress_core::value::{Object, TypeName, Value};
use ferropress_render::NoCustomBlocks;
use ferropress_render_form::SiteSettings;

use super::delivery::manage::deliveries_of;
use super::test_support::{form, store};
use super::*;

const T0: i64 = 1_700_000_000_000;

fn key() -> SigningKey {
    SigningKey::derive_from_secret("test-secret")
}

/// Two actions: `a1` on `ok` alone, `a2` on `suspect` too.
fn actions() -> serde_json::Value {
    json!([
        {"id": "a1", "kind": "webhook", "config": {"url": "https://x.example/"}},
        {"id": "a2", "kind": "webhook", "config": {"url": "https://x.example/"},
            "on_suspect": true},
    ])
}

async fn post(store: &dyn RhypeStore, form: &FormRecord, body: &str) -> Intake {
    let posted = PostedForm::parse(body.as_bytes()).expect("parses");
    submit(store, &key(), form, &posted, Some("/contact"), T0)
        .await
        .expect("intake")
}

async fn submissions(store: &dyn RhypeStore) -> Vec<Object> {
    store
        .scan(&TypeName::from(FORM_SUBMISSION_TYPE))
        .await
        .expect("scan")
}

fn json_of(row: &Object, field: &str) -> serde_json::Value {
    match row.get(field) {
        Some(Value::Json(j)) => j.clone(),
        other => panic!("{field}: {other:?}"),
    }
}

#[tokio::test]
async fn a_good_post_is_stored_with_its_definition_and_a_delivery_per_action() {
    let store = store();
    let store = store.as_ref();
    let form = form(store, Retention::Days(30), actions()).await;
    let Intake::Stored(stored) = post(store, &form, "email=ann%40example.org&x=1").await else {
        panic!("not stored");
    };
    assert_eq!(stored.verdict, Verdict::Ok);
    assert!(stored.actions_due);

    let rows = submissions(store).await;
    assert_eq!(rows.len(), 1);
    let row = &rows[0];
    assert_eq!(row.get("uuid"), Some(&Value::String(stored.uuid.clone())));
    assert_eq!(row.get("verdict"), Some(&Value::String("ok".to_owned())));
    assert_eq!(row.get("read"), Some(&Value::Bool(false)));
    assert_eq!(row.get("created_at"), Some(&Value::DateTime(T0)));
    assert_eq!(
        row.get("source_path"),
        Some(&Value::String("/contact".to_owned()))
    );
    assert_eq!(json_of(row, "values"), json!({"email": "ann@example.org"}));
    // Recorded, and alone no reason for suspicion (D6).
    assert_eq!(json_of(row, "signals"), json!(["no_ticket"]));
    assert_eq!(json_of(row, "meta"), json!({}));
    let definition = latest_definition(store, &form.uuid).await.unwrap();
    for (field, id) in [("form", form.id), ("definition", definition.id)] {
        let linked = store
            .get_links(&Edge {
                type_name: TypeName::from(FORM_SUBMISSION_TYPE),
                id: row.id,
                field: field.to_owned(),
            })
            .await
            .unwrap();
        let ids: Vec<_> = linked.iter().map(|(to, _)| *to).collect();
        assert_eq!(ids, [id], "{field}");
    }
    let deliveries = deliveries_of(store, &stored.uuid).await.unwrap();
    assert_eq!(deliveries.len(), 2);
    assert!(deliveries.iter().all(|d| d.state == DeliveryState::Pending));
}

/// The verdict and the signals each post gets, and which deliveries may run.
#[tokio::test]
async fn the_honeypot_and_the_ticket_decide_the_verdict() {
    let store = store();
    let store = store.as_ref();
    let form = form(store, Retention::Days(30), actions()).await;
    let trap = honeypot_name(&form.uuid);
    let ticket = |at: i64| mint_ticket(&key(), &form.uuid, at);
    let forged = mint_ticket(
        &SigningKey::derive_from_secret("guess"),
        &form.uuid,
        T0 - 9_000,
    );
    let elsewhere = mint_ticket(&key(), "another-form", T0 - 9_000);
    use DeliveryState::{Held, Pending};
    for (extra, verdict, signals, states) in [
        (
            format!("&fp_ticket={}", ticket(T0 - 3_000)),
            Verdict::Ok,
            json!([]),
            [Pending, Pending],
        ),
        (
            format!("&fp_ticket={}", ticket(T0 - 2_999)),
            Verdict::Suspect,
            json!(["ticket_early"]),
            [Held, Pending],
        ),
        (
            format!("&fp_ticket={}", ticket(T0 - TICKET_TTL_MS - 1)),
            Verdict::Suspect,
            json!(["ticket_expired"]),
            [Held, Pending],
        ),
        (
            format!("&fp_ticket={forged}"),
            Verdict::Suspect,
            json!(["ticket_invalid"]),
            [Held, Pending],
        ),
        (
            format!("&fp_ticket={elsewhere}"),
            Verdict::Suspect,
            json!(["ticket_invalid"]),
            [Held, Pending],
        ),
        (
            format!("&{trap}=x&fp_ticket={}", ticket(T0 - 9_000)),
            Verdict::Spam,
            json!(["honeypot"]),
            [Held, Held],
        ),
        // Posted empty first, then filled: still filled.
        (
            format!("&{trap}=&{trap}=x"),
            Verdict::Spam,
            json!(["honeypot", "no_ticket"]),
            [Held, Held],
        ),
        // As every browser posts it.
        (
            format!("&{trap}="),
            Verdict::Ok,
            json!(["no_ticket"]),
            [Pending, Pending],
        ),
    ] {
        let Intake::Stored(stored) = post(store, &form, &format!("email=a%40b.co{extra}")).await
        else {
            panic!("{extra}: not stored");
        };
        assert_eq!(stored.verdict, verdict, "{extra}");
        assert_eq!(stored.actions_due, states.contains(&Pending), "{extra}");
        let row = submissions(store)
            .await
            .into_iter()
            .find(|r| r.get("uuid") == Some(&Value::String(stored.uuid.clone())))
            .expect("row");
        assert_eq!(json_of(&row, "signals"), signals, "{extra}");
        let mut deliveries = deliveries_of(store, &stored.uuid).await.unwrap();
        deliveries.sort_by(|a, b| a.key.cmp(&b.key));
        let got: Vec<_> = deliveries.iter().map(|d| d.state).collect();
        assert_eq!(got, states, "{extra}");
    }
}

#[tokio::test]
async fn an_invalid_post_stores_nothing() {
    let store = store();
    let form = form(store.as_ref(), Retention::Days(30), actions()).await;
    let Intake::Invalid(errors) = post(store.as_ref(), &form, "email=nope").await else {
        panic!("accepted");
    };
    assert_eq!(errors.keys().collect::<Vec<_>>(), ["email"]);
    assert!(submissions(store.as_ref()).await.is_empty());
}

/// Nothing can verify a challenge yet, so a form asking for one takes no posts at all
/// rather than unchecked ones.
#[tokio::test]
async fn a_challenge_nothing_can_check_is_never_passed() {
    let store = store();
    let mut form = form(store.as_ref(), Retention::Days(30), actions()).await;
    form.settings.antispam.challenge = Some("acme/puzzle".to_owned());
    assert_eq!(
        post(store.as_ref(), &form, "email=a%40b.co&fp_challenge=pass").await,
        Intake::ChallengeFailed
    );
    assert!(submissions(store.as_ref()).await.is_empty());
}

/// A page rendered before the form gained a required field: the post is checked against
/// the form as it is now, and what its own version allowed doesn't matter.
#[tokio::test]
async fn a_stale_page_is_checked_against_the_current_definition() {
    let store = store();
    let store = store.as_ref();
    let old = form(store, Retention::Days(30), json!([])).await;
    let body = BlockTree::from_json_value(json!({"schema_version": 1, "blocks": [
        {"uid": "f-email", "kind": {"type": "form_field", "name": "email",
            "label": "Your email", "control": {"type": "email"}}},
        {"uid": "f-ok", "kind": {"type": "form_field", "name": "consent", "required": true,
            "label": "I agree", "control": {"type": "checkbox"}}},
        {"uid": "go", "kind": {"type": "form_submit", "label": "Send"}}
    ]}))
    .unwrap();
    let input = FormInput {
        title: old.title.clone(),
        status: old.status,
        body,
        settings: old.settings.clone(),
    };
    let new = save_form(store, &old.uuid, old.rev, input, T0)
        .await
        .unwrap();
    assert_eq!(new.definition_version, 2);
    let Intake::Invalid(errors) = post(store, &new, "fp_v=1&email=a%40b.co").await else {
        panic!("accepted");
    };
    assert_eq!(errors.keys().collect::<Vec<_>>(), ["consent"]);
    assert!(submissions(store).await.is_empty());
}

/// Posts arriving together all land: none loses a race to another.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn posts_at_the_same_moment_are_all_stored() {
    let store = store();
    let form = Arc::new(form(store.as_ref(), Retention::Days(30), actions()).await);
    let tasks: Vec<_> = (0..40)
        .map(|i| {
            let (store, form) = (Arc::clone(&store), Arc::clone(&form));
            tokio::spawn(async move {
                let posted = PostedForm::parse(format!("email=a{i}%40b.co").as_bytes()).unwrap();
                submit(store.as_ref(), &key(), &form, &posted, None, T0).await
            })
        })
        .collect();
    for task in tasks {
        assert!(matches!(task.await.unwrap(), Ok(Intake::Stored(_))));
    }
    assert_eq!(submissions(store.as_ref()).await.len(), 40);
}

/// The form shown again after an invalid post: the typed values escaped and in place, the
/// error by its field, and its images loadable.
#[tokio::test]
async fn the_form_shown_again_keeps_what_was_typed_and_its_pictures() {
    let store = store();
    let mut form = form(store.as_ref(), Retention::Days(30), json!([])).await;
    let token = "018f3c2a-7b19-7c44-9e0d-2a1f6b8e5d90";
    form.body = BlockTree::from_json_value(json!({"schema_version": 1, "blocks": [
        {"uid": "i", "kind": {"type": "image", "media": token, "alt": "A picture"}},
        {"uid": "f-email", "kind": {"type": "form_field", "name": "email",
            "label": "Your email", "control": {"type": "email"}}},
        {"uid": "go", "kind": {"type": "form_submit", "label": "Send"}}
    ]}))
    .unwrap();
    let posted = PostedForm::parse(b"email=%22%3E%3Cscript%3Ealert(1)%3C%2Fscript%3E").unwrap();
    let html = filled_form(
        &store,
        &NoCustomBlocks,
        &SiteSettings::default(),
        &form,
        &posted,
        [("email".to_owned(), "Enter an email address.".to_owned())].into(),
        Some("/contact"),
    )
    .await
    .into_string();
    assert!(html.contains(&format!("src=\"/media/{token}\"")), "{html}");
    assert!(html.contains("Enter an email address."), "{html}");
    assert!(html.contains("&quot;&gt;&lt;script&gt;alert(1)"), "{html}");
    assert!(!html.contains("<script>alert"), "{html}");
    assert!(
        html.contains("name=\"fp_from\" value=\"/contact\""),
        "{html}"
    );
}

/// Callers log a store's error, and the store may quote the row it refused.
#[test]
fn a_store_error_never_carries_what_the_visitor_typed() {
    let typed = "ann@example.org";
    for error in [
        CoreError::Store(format!("bad row {typed}")),
        CoreError::Validation(typed.to_owned()),
        CoreError::TypeMismatch {
            type_name: FORM_SUBMISSION_TYPE.to_owned(),
            field: "values".to_owned(),
            detail: typed.to_owned(),
        },
    ] {
        let shown = super::intake::without_values(error);
        assert!(!format!("{shown} {shown:?}").contains(typed), "{shown:?}");
    }
}
