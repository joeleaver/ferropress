//! The form service against an embedded store.

use std::collections::BTreeMap;
use std::sync::Arc;

use serde_json::json;

use ferropress_core::BlockTree;
use ferropress_core::POST_TYPE;
use ferropress_core::forms::{FORM_DEFINITION_TYPE, FormSettings, FormStatus};
use ferropress_core::media_usage::{self, HolderKind, MediaRefs};
use ferropress_core::store::RhypeStore;
use ferropress_core::value::{FieldMap, TypeName, Value};
use ferropress_store_embedded::EmbeddedStore;

use super::*;

fn store() -> Arc<dyn RhypeStore> {
    Arc::new(EmbeddedStore::open_in_memory().expect("open in-memory store"))
}

fn field(name: &str, control: serde_json::Value) -> serde_json::Value {
    json!({"uid": format!("f-{name}"), "kind": {
        "type": "form_field", "name": name, "label": name, "control": control
    }})
}

fn body(fields: Vec<serde_json::Value>) -> BlockTree {
    let mut blocks = vec![
        json!({"uid": "intro", "kind": {"type": "paragraph", "runs": [{"text": "Say hello."}]}}),
    ];
    blocks.extend(fields);
    blocks.push(json!({"uid": "go", "kind": {"type": "form_submit", "label": "Send"}}));
    BlockTree::from_json_value(json!({"schema_version": 1, "blocks": blocks})).expect("body")
}

fn contact() -> FormInput {
    FormInput {
        title: "Contact".to_owned(),
        status: FormStatus::Open,
        body: body(vec![
            field("email", json!({"type": "email"})),
            field("message", json!({"type": "textarea"})),
        ]),
        settings: FormSettings::default(),
    }
}

#[tokio::test]
async fn create_writes_the_form_and_its_first_definition() {
    let store = store();
    let form = create_form(store.as_ref(), contact(), 1_000).await.unwrap();
    assert_eq!(
        (form.title.as_str(), form.rev, form.definition_version),
        ("Contact", 1, 1)
    );
    assert_eq!(form.status, FormStatus::Open);
    assert_eq!(form.actions, json!([]));
    assert_eq!(form.trashed_at, None);
    let def = latest_definition(store.as_ref(), &form.uuid).await.unwrap();
    assert_eq!(def.version, 1);
    let names: Vec<_> = def.fields.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(names, ["email", "message"]);
    assert_eq!(get_form(store.as_ref(), &form.uuid).await.unwrap(), form);
    assert_eq!(list_forms(store.as_ref(), false).await.unwrap(), vec![form]);
}

#[tokio::test]
async fn a_form_over_the_size_budget_is_refused_and_nothing_is_written() {
    let store = store();
    let textarea = json!({"type": "textarea", "max_len": 20_000});
    let mut input = contact();
    input.body = body(
        (1..=5)
            .map(|i| field(&format!("message{i}"), textarea.clone()))
            .collect(),
    );
    match create_form(store.as_ref(), input, 1).await {
        Err(FormError::Invalid(msg)) => {
            assert!(msg.contains("the limit is 1,048,576"), "{msg}");
        }
        other => panic!("expected the budget refusal, got {other:?}"),
    }
    assert!(list_forms(store.as_ref(), false).await.unwrap().is_empty());
    let defs = store
        .scan(&TypeName::from(FORM_DEFINITION_TYPE))
        .await
        .unwrap();
    assert!(defs.is_empty());

    // Four fit; a save adding the fifth is refused the same way.
    let mut four = contact();
    four.body = body(
        (1..=4)
            .map(|i| field(&format!("message{i}"), textarea.clone()))
            .collect(),
    );
    let form = create_form(store.as_ref(), four, 1)
        .await
        .expect("four fit");
    let mut five = contact();
    five.body = body(
        (1..=5)
            .map(|i| field(&format!("message{i}"), textarea.clone()))
            .collect(),
    );
    assert!(matches!(
        save_form(store.as_ref(), &form.uuid, form.rev, five, 2).await,
        Err(FormError::Invalid(_))
    ));
    assert_eq!(get_form(store.as_ref(), &form.uuid).await.unwrap(), form);
}

#[tokio::test]
async fn bad_input_is_refused() {
    let store = store();
    let mut untitled = contact();
    untitled.title = "  ".to_owned();
    assert!(matches!(
        create_form(store.as_ref(), untitled, 1).await,
        Err(FormError::Invalid(_))
    ));

    let mut no_submit = contact();
    no_submit.body = BlockTree::from_json_value(json!({"schema_version": 1, "blocks": [
        field("email", json!({"type": "email"}))
    ]}))
    .unwrap();
    assert!(matches!(
        create_form(store.as_ref(), no_submit, 1).await,
        Err(FormError::Invalid(_))
    ));

    let mut until_delivered = contact();
    until_delivered.settings.retention = ferropress_core::forms::Retention::UntilDelivered;
    assert!(matches!(
        create_form(store.as_ref(), until_delivered, 1).await,
        Err(FormError::Invalid(_))
    ));

    let mut redirect = contact();
    redirect.settings =
        FormSettings::from_json(json!({"redirect_to": {"kind": "page", "id": 99}})).unwrap();
    match create_form(store.as_ref(), redirect, 1).await {
        Err(FormError::Invalid(msg)) => assert!(msg.contains("no page #99"), "{msg}"),
        other => panic!("expected a refusal, got {other:?}"),
    }
}

#[tokio::test]
async fn saves_version_the_definition_only_when_fields_change() {
    let store = store();
    let form = create_form(store.as_ref(), contact(), 1).await.unwrap();

    // Prose, title and settings alone: no new version.
    let mut prose = contact();
    prose.title = "Write to us".to_owned();
    prose.settings.success_message = "Got it.".to_owned();
    let saved = save_form(store.as_ref(), &form.uuid, 1, prose, 2)
        .await
        .unwrap();
    assert_eq!((saved.rev, saved.definition_version), (2, 1));
    assert_eq!(saved.title, "Write to us");
    assert_eq!(saved.updated_at, 2);

    // A new field: version 2, and version 1 is kept as it was.
    let mut more = contact();
    more.body = body(vec![
        field("email", json!({"type": "email"})),
        field("message", json!({"type": "textarea"})),
        field("phone", json!({"type": "tel"})),
    ]);
    let saved = save_form(store.as_ref(), &form.uuid, 2, more, 3)
        .await
        .unwrap();
    assert_eq!((saved.rev, saved.definition_version), (3, 2));
    assert_eq!(
        latest_definition(store.as_ref(), &form.uuid)
            .await
            .unwrap()
            .fields
            .len(),
        3
    );
    assert_eq!(
        definition(store.as_ref(), &form.uuid, 1)
            .await
            .unwrap()
            .fields
            .len(),
        2
    );

    // A stale editor is refused, and nothing changes.
    match save_form(store.as_ref(), &form.uuid, 2, contact(), 4).await {
        Err(FormError::Stale {
            expected: 2,
            current: 3,
        }) => {}
        other => panic!("expected Stale, got {other:?}"),
    }
    assert_eq!(get_form(store.as_ref(), &form.uuid).await.unwrap(), saved);
}

#[tokio::test]
async fn a_save_never_touches_the_actions() {
    let store = store();
    let form = create_form(store.as_ref(), contact(), 1).await.unwrap();
    let actions = json!([{"id": "a1", "plugin": "mailer"}]);
    store
        .update(
            &TypeName::from(ferropress_core::forms::FORM_TYPE),
            form.id,
            FieldMap::from([("actions".to_owned(), Value::Json(actions.clone()))]),
        )
        .await
        .unwrap();
    let saved = save_form(store.as_ref(), &form.uuid, 1, contact(), 2)
        .await
        .unwrap();
    assert_eq!(saved.actions, actions);
    assert_eq!(saved.action_count(), 1);
}

#[tokio::test]
async fn trash_restore_and_delete() {
    let store = store();
    let form = create_form(store.as_ref(), contact(), 1).await.unwrap();
    assert!(matches!(
        delete_form(store.as_ref(), &form.uuid).await,
        Err(FormError::NotTrashed)
    ));

    // A post embeds it.
    let mut row = FieldMap::from([(
        "block_tree".to_owned(),
        Value::Json(json!({"schema_version": 1, "blocks": [
            {"uid": "e", "kind": {"type": "form_embed", "form": form.uuid}}
        ]})),
    )]);
    row.insert("slug".to_owned(), Value::String("contact-us".to_owned()));
    let post =
        media_usage::create_holder(store.as_ref(), HolderKind::Post, row, MediaRefs::of_content)
            .await
            .unwrap();
    assert_eq!(
        embedded_in(store.as_ref(), &form.uuid).await.unwrap(),
        BTreeMap::from([(HolderKind::Post, vec![post])])
    );

    let trashed = trash_form(store.as_ref(), &form.uuid, 5).await.unwrap();
    assert_eq!(
        (trashed.trashed_at, trashed.status, trashed.rev),
        (Some(5), FormStatus::Open, 2)
    );
    assert_eq!(
        list_forms(store.as_ref(), true).await.unwrap(),
        vec![trashed.clone()]
    );
    assert!(list_forms(store.as_ref(), false).await.unwrap().is_empty());
    assert!(matches!(
        save_form(store.as_ref(), &form.uuid, 2, contact(), 6).await,
        Err(FormError::Trashed)
    ));
    match delete_form(store.as_ref(), &form.uuid).await {
        Err(FormError::Embedded(what)) => assert_eq!(what, format!("post #{}", post.0)),
        other => panic!("expected Embedded, got {other:?}"),
    }

    let restored = restore_form(store.as_ref(), &form.uuid, 7).await.unwrap();
    assert_eq!((restored.trashed_at, restored.rev), (None, 3));

    // The post lets go of it; trashed again, it deletes with its definitions.
    media_usage::update_holder(
        store.as_ref(),
        HolderKind::Post,
        post,
        FieldMap::from([(
            "block_tree".to_owned(),
            Value::Json(json!({"schema_version": 1, "blocks": []})),
        )]),
        MediaRefs::of_content,
    )
    .await
    .unwrap();
    trash_form(store.as_ref(), &form.uuid, 8).await.unwrap();
    assert_eq!(
        submission_count(store.as_ref(), &form.uuid).await.unwrap(),
        0
    );
    delete_form(store.as_ref(), &form.uuid)
        .await
        .expect("delete");
    assert!(matches!(
        get_form(store.as_ref(), &form.uuid).await,
        Err(FormError::NotFound(_))
    ));
    assert!(
        store
            .scan(&TypeName::from(FORM_DEFINITION_TYPE))
            .await
            .unwrap()
            .is_empty()
    );
    assert!(store.get(&TypeName::from(POST_TYPE), post).await.is_ok());
}

#[tokio::test]
async fn the_permanent_delete_is_guarded_on_the_rev_it_read() {
    // A restore landing between delete_form's read and its delete changes the rev, so
    // the delete's guard (the rev it read) fails and the form stays.
    let store = store();
    let form = create_form(store.as_ref(), contact(), 1).await.unwrap();
    let trashed = trash_form(store.as_ref(), &form.uuid, 2).await.unwrap();
    restore_form(store.as_ref(), &form.uuid, 3).await.unwrap();
    let stale = ferropress_core::txn::Guard::field_eq(
        "rev",
        ferropress_core::txn::GuardValue::U64(trashed.rev),
    );
    let result = ferropress_core::id_fence::delete_retiring_id_if(
        store.as_ref(),
        &TypeName::from(ferropress_core::forms::FORM_TYPE),
        form.id,
        stale,
    )
    .await;
    assert!(
        matches!(result, Err(ferropress_core::CoreError::Conflict(_))),
        "{result:?}"
    );
    assert!(get_form(store.as_ref(), &form.uuid).await.is_ok());
}

#[tokio::test]
async fn a_form_is_a_media_holder() {
    // A form's body may show images: the media it shows can't be deleted, a save that
    // drops the image releases it, and a body adding media that doesn't exist is refused.
    let store = store();
    let media_type = TypeName::from(ferropress_core::MEDIA_TYPE);
    let pic = store
        .create(
            &media_type,
            FieldMap::from([
                ("uuid".to_owned(), Value::String("abc123".to_owned())),
                (
                    "blob_key".to_owned(),
                    Value::String("media/abc123".to_owned()),
                ),
            ]),
        )
        .await
        .unwrap();
    let image =
        |media: &str| json!({"uid": "pic", "kind": {"type": "image", "media": media, "alt": ""}});
    let with_image = |media: &str| {
        let mut input = contact();
        input.body = body(vec![image(media), field("email", json!({"type": "email"}))]);
        input
    };

    match create_form(store.as_ref(), with_image("dead00"), 1).await {
        Err(FormError::MissingMedia(refs)) => assert!(refs.uuids.contains("dead00")),
        other => panic!("expected MissingMedia, got {other:?}"),
    }
    assert!(list_forms(store.as_ref(), false).await.unwrap().is_empty());

    let form = create_form(store.as_ref(), with_image("abc123"), 1)
        .await
        .unwrap();
    assert!(matches!(
        store.delete(&media_type, pic).await,
        Err(ferropress_core::CoreError::DeleteDenied { .. })
    ));
    let key = ferropress_core::media_usage::row_key(HolderKind::Form, form.id);
    assert!(
        ferropress_core::media_usage::current_set(store.as_ref(), &key)
            .await
            .unwrap()
            .is_some(),
        "the pending key was renamed to the form's"
    );

    assert!(matches!(
        save_form(store.as_ref(), &form.uuid, 1, with_image("dead00"), 2).await,
        Err(FormError::MissingMedia(_))
    ));
    save_form(store.as_ref(), &form.uuid, 1, contact(), 2)
        .await
        .unwrap();
    store
        .delete(&media_type, pic)
        .await
        .expect("released by the save");
}

/// A form's fields shadow the form element's own properties (`children`, `dataset`, ...), so
/// the enhancer may read only camelCase members of a form: a field name is always lowercase.
#[test]
fn the_forms_script_reads_no_property_a_field_name_could_shadow() {
    let code: Vec<&str> = FORMS_SCRIPT
        .lines()
        .filter(|l| !l.trim_start().starts_with("//") && !l.starts_with("const SELECTOR"))
        .collect();
    let members: Vec<&str> = code
        .iter()
        .flat_map(|line| line.split("form.").skip(1))
        .map(|rest| {
            let end = rest
                .find(|c: char| !c.is_ascii_alphanumeric())
                .unwrap_or(rest.len());
            &rest[..end]
        })
        .collect();
    assert!(members.contains(&"getAttribute"), "{members:?}");
    for member in members {
        assert!(
            member.chars().any(|c| c.is_ascii_uppercase()),
            "a field could be named {member:?}: reach it some other way"
        );
    }
}
