//! The form types and the form usage index (`ferropress_core::form_usage`): both adapters
//! must refuse to delete a form a post embeds (`DeleteDenied` by `FormUsage.forms`), keep
//! a holder's form set in one transaction with the holder, refuse a new embed of a form
//! that is gone or in the trash without writing anything, and cascade a form's delete to
//! its definitions, submissions and deliveries.

use std::collections::BTreeSet;

use serde_json::json;

use ferropress_core::POST_TYPE;
use ferropress_core::error::CoreError;
use ferropress_core::form_usage::{self, FORM_USAGE_TYPE};
use ferropress_core::forms::{
    FORM_DEFINITION_TYPE, FORM_DELIVERY_TYPE, FORM_SUBMISSION_TYPE, FORM_TYPE,
};
use ferropress_core::media_usage::{
    self, HolderKind, MediaRefs, PENDING_PREFIX, UsageError, row_key,
};
use ferropress_core::query::Edge;
use ferropress_core::store::RhypeStore;
use ferropress_core::txn::{RowRef, Transaction};
use ferropress_core::value::{FieldMap, ObjectId, TypeName, Value};

use crate::{fields, s};

/// A form uuid (hex, as an embed requires) standing for `name`.
fn tok(name: &str) -> String {
    name.bytes().map(|b| format!("{b:02x}")).collect()
}

async fn form(store: &dyn RhypeStore, name: &str, trashed: bool) -> ObjectId {
    let mut row = fields([("uuid", s(&tok(name))), ("status", s("open"))]);
    if trashed {
        row.insert("trashed_at".to_owned(), Value::DateTime(1));
    }
    store
        .create(&TypeName::from(FORM_TYPE), row)
        .await
        .expect("create form")
}

fn body_embedding(name: Option<&str>) -> FieldMap {
    let blocks = match name {
        Some(n) => json!([{"uid": "e", "kind": {"type": "form_embed", "form": tok(n)}}]),
        None => json!([]),
    };
    fields([(
        "block_tree",
        Value::Json(json!({"schema_version": 1, "blocks": blocks})),
    )])
}

/// The forms the form set under `key` lists, or `None` without a set.
async fn listed(store: &dyn RhypeStore, key: &str) -> Option<BTreeSet<ObjectId>> {
    let set = form_usage::current_set(store, key)
        .await
        .expect("read set")?;
    Some(
        store
            .get_links(&Edge {
                type_name: TypeName::from(FORM_USAGE_TYPE),
                id: set,
                field: "forms".to_owned(),
            })
            .await
            .expect("set links")
            .into_iter()
            .map(|(id, _)| id)
            .collect(),
    )
}

async fn save(store: &dyn RhypeStore, post: ObjectId, patch: FieldMap) -> Result<(), UsageError> {
    media_usage::update_holder(store, HolderKind::Post, post, patch, MediaRefs::of_content).await
}

async fn delete_form(store: &dyn RhypeStore, id: ObjectId) -> Result<(), CoreError> {
    store.delete(&TypeName::from(FORM_TYPE), id).await
}

/// A post created embedding a form indexes it under its final key, so deleting the form
/// is refused; a save that drops the embed releases it (and the set goes); deleting the
/// form then takes its definitions, submissions and deliveries with it.
pub async fn an_embedded_form_is_kept_and_its_rows_cascade(store: &dyn RhypeStore) {
    let f = form(store, "fu-cascade", false).await;
    let mut row = body_embedding(Some("fu-cascade"));
    row.insert("slug".to_owned(), s("fu-cascade-post"));
    let p = media_usage::create_holder(store, HolderKind::Post, row, MediaRefs::of_content)
        .await
        .expect("create post");
    let key = row_key(HolderKind::Post, p);
    assert_eq!(listed(store, &key).await, Some(BTreeSet::from([f])));
    let pending = store
        .scan(&TypeName::from(FORM_USAGE_TYPE))
        .await
        .unwrap()
        .into_iter()
        .filter(|set| {
            matches!(set.get("holder"), Some(Value::String(k)) if k.starts_with(PENDING_PREFIX))
        })
        .count();
    assert_eq!(pending, 0, "the pending key was renamed");
    match delete_form(store, f).await {
        Err(CoreError::DeleteDenied {
            type_name,
            by_type,
            by_field,
            ..
        }) if type_name == FORM_TYPE && by_type == FORM_USAGE_TYPE && by_field == "forms" => {}
        other => panic!("expected DeleteDenied by FormUsage.forms, got {other:?}"),
    }
    assert_eq!(
        form_usage::holders_of(store, f).await.unwrap()[&HolderKind::Post],
        vec![p]
    );

    // The form's own rows, as the form service and intake write them.
    let mut txn = Transaction::new();
    let def = txn.create_row(
        FORM_DEFINITION_TYPE,
        fields([("key", s(&format!("{}:1", tok("fu-cascade"))))]),
    );
    txn.link(FORM_DEFINITION_TYPE, def, "form", f);
    let sub = txn.create_row(FORM_SUBMISSION_TYPE, fields([("uuid", s("fu-sub"))]));
    txn.link(FORM_SUBMISSION_TYPE, sub, "form", f);
    txn.link(FORM_SUBMISSION_TYPE, sub, "definition", def);
    let delivery = txn.create_row(FORM_DELIVERY_TYPE, fields([("key", s("fu-sub:a1"))]));
    txn.link(FORM_DELIVERY_TYPE, delivery, "submission", sub);
    let made = store.transaction(txn).await.expect("form rows");

    save(store, p, body_embedding(None))
        .await
        .expect("drop the embed");
    assert_eq!(listed(store, &key).await, None, "no embed, no set");
    delete_form(store, f).await.expect("released form deletes");
    for (type_name, id) in [
        (FORM_DEFINITION_TYPE, made.created[0]),
        (FORM_SUBMISSION_TYPE, made.created[1]),
        (FORM_DELIVERY_TYPE, made.created[2]),
    ] {
        assert!(
            matches!(
                store.get(&TypeName::from(type_name), id).await,
                Err(CoreError::NotFound { .. })
            ),
            "{type_name} went with its form"
        );
    }
}

/// A save adding an embed of a form that doesn't exist, or is in the trash, writes
/// nothing; a save keeping an embed of a form trashed since goes through, and the trashed
/// form stays protected.
pub async fn a_new_embed_needs_an_available_form(store: &dyn RhypeStore) {
    let p = store
        .create(
            &TypeName::from(POST_TYPE),
            fields([("slug", s("fu-avail-post"))]),
        )
        .await
        .unwrap();
    let key = row_key(HolderKind::Post, p);
    match save(store, p, body_embedding(Some("fu-nowhere"))).await {
        Err(UsageError::MissingForms(uuids)) => {
            assert_eq!(uuids, BTreeSet::from([tok("fu-nowhere")]));
        }
        other => panic!("expected MissingForms, got {other:?}"),
    }
    let trashed = form(store, "fu-avail-trashed", true).await;
    assert!(matches!(
        save(store, p, body_embedding(Some("fu-avail-trashed"))).await,
        Err(UsageError::MissingForms(_))
    ));
    let row = store.get(&TypeName::from(POST_TYPE), p).await.unwrap();
    assert!(
        row.get("block_tree").is_none_or(|v| *v == Value::Null),
        "nothing was written"
    );
    assert_eq!(listed(store, &key).await, None);

    // Embedded while available, then trashed: a later save may keep it.
    store
        .update(
            &TypeName::from(FORM_TYPE),
            trashed,
            fields([("trashed_at", Value::Null)]),
        )
        .await
        .unwrap();
    save(store, p, body_embedding(Some("fu-avail-trashed")))
        .await
        .expect("embed an open form");
    store
        .update(
            &TypeName::from(FORM_TYPE),
            trashed,
            fields([("trashed_at", Value::DateTime(2))]),
        )
        .await
        .unwrap();
    let mut resave = body_embedding(Some("fu-avail-trashed"));
    resave.insert("slug".to_owned(), s("fu-avail-renamed"));
    save(store, p, resave).await.expect("keep the embed");
    assert_eq!(listed(store, &key).await, Some(BTreeSet::from([trashed])));
    assert!(
        delete_form(store, trashed).await.is_err(),
        "still protected"
    );
}

/// A form set a crash left under a pending key is settled at boot: the holder gets its
/// set under its own key and the pending one goes.
pub async fn form_reconcile_settles_a_pending_set(store: &dyn RhypeStore) {
    let f = form(store, "fu-reconcile", false).await;
    let mut row = body_embedding(Some("fu-reconcile"));
    row.insert("slug".to_owned(), s("fu-reconcile-post"));
    let p = store.create(&TypeName::from(POST_TYPE), row).await.unwrap();
    let pending = format!("{PENDING_PREFIX}fu-reconcile");
    let mut txn = Transaction::new();
    form_usage::stage_replace(
        &mut txn,
        HolderKind::Post,
        &pending,
        RowRef::Existing(p),
        None,
        &BTreeSet::from([f]),
    );
    store.transaction(txn).await.unwrap();

    assert!(form_usage::reconcile_all(store).await.unwrap() >= 2);
    assert_eq!(
        listed(store, &row_key(HolderKind::Post, p)).await,
        Some(BTreeSet::from([f]))
    );
    assert_eq!(listed(store, &pending).await, None);
    assert_eq!(
        form_usage::reconcile_all(store).await.unwrap(),
        0,
        "a second run finds the index in line"
    );
}
