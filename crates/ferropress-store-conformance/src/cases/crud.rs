//! Create / read / update / delete, batches, scans, the error mapping of the write
//! path (NotFound, UniqueViolation, TypeMismatch), and deletes that retire their id.

use ferropress_core::error::CoreError;
use ferropress_core::id_fence::{delete_all_retiring_ids, delete_retiring_id};
use ferropress_core::store::RhypeStore;
use ferropress_core::value::{ObjectId, TypeName, Value};
use ferropress_core::{ID_FENCE_TYPE, POST_TYPE, TAXONOMY_TYPE};

use crate::{fields, s};

fn post() -> TypeName {
    TypeName::from(POST_TYPE)
}

/// Every value kind a Post carries survives a create/get round trip, and an
/// update merges (untouched fields stay).
pub async fn create_get_update_round_trip(store: &dyn RhypeStore) {
    let block_tree = serde_json::json!({"blocks": [{"uid": "u1", "kind": "paragraph"}]});
    let id = store
        .create(
            &post(),
            fields([
                ("slug", s("hello \"quoted\" \\ world")),
                ("title", s("Line one\nline two\ttabbed")),
                ("block_tree", Value::Json(block_tree.clone())),
                ("created_at", Value::DateTime(1_700_000_000_123)),
            ]),
        )
        .await
        .expect("create");

    let got = store.get(&post(), id).await.expect("get");
    assert_eq!(got.id, id);
    assert_eq!(got.get("slug"), Some(&s("hello \"quoted\" \\ world")));
    assert_eq!(got.get("title"), Some(&s("Line one\nline two\ttabbed")));
    assert_eq!(got.get("block_tree"), Some(&Value::Json(block_tree)));
    assert_eq!(
        got.get("created_at"),
        Some(&Value::DateTime(1_700_000_000_123))
    );

    store
        .update(&post(), id, fields([("title", s("Retitled"))]))
        .await
        .expect("update");
    let got = store.get(&post(), id).await.expect("get after update");
    assert_eq!(got.get("title"), Some(&s("Retitled")));
    assert_eq!(
        got.get("slug"),
        Some(&s("hello \"quoted\" \\ world")),
        "an update merges; untouched fields stay"
    );
}

/// Missing objects are `NotFound` naming the type and id, for get, update and
/// delete alike, whatever the id (one above `i64::MAX` included); a deleted
/// object reads as missing.
pub async fn missing_objects_are_not_found(store: &dyn RhypeStore) {
    for missing in [ObjectId(9_999_999), ObjectId(u64::MAX)] {
        for result in [
            store.get(&post(), missing).await.map(|_| ()),
            store
                .update(&post(), missing, fields([("title", s("x"))]))
                .await,
            store.delete(&post(), missing).await,
        ] {
            match result {
                Err(CoreError::NotFound { type_name, id }) => {
                    assert_eq!((type_name.as_str(), id), (POST_TYPE, missing.0));
                }
                other => panic!("expected NotFound for {missing:?}, got {other:?}"),
            }
        }
    }

    let id = store
        .create(&post(), fields([("slug", s("doomed"))]))
        .await
        .expect("create");
    store.delete(&post(), id).await.expect("delete");
    assert!(matches!(
        store.get(&post(), id).await,
        Err(CoreError::NotFound { .. })
    ));
}

/// An unknown type is `NotFound` for the type (id 0).
pub async fn unknown_type_is_not_found(store: &dyn RhypeStore) {
    let err = store
        .scan(&TypeName::from("NoSuchType"))
        .await
        .expect_err("unknown type");
    assert!(
        matches!(&err, CoreError::NotFound { type_name, id: 0 } if type_name == "NoSuchType"),
        "{err:?}"
    );
}

/// `create_batch` returns one id per row in order; `get_many` skips missing
/// ids (one above `i64::MAX` included) and returns the rest sorted by id,
/// deduplicated; `scan` sees them all.
pub async fn batches_get_many_and_scan(store: &dyn RhypeStore) {
    let ids = store
        .create_batch(
            &post(),
            vec![
                fields([("slug", s("b1"))]),
                fields([("slug", s("b2"))]),
                fields([("slug", s("b3"))]),
            ],
        )
        .await
        .expect("batch");
    assert_eq!(ids.len(), 3);
    for (id, slug) in ids.iter().zip(["b1", "b2", "b3"]) {
        let got = store.get(&post(), *id).await.expect("get");
        assert_eq!(got.get("slug"), Some(&s(slug)));
    }
    assert!(
        store
            .create_batch(&post(), Vec::new())
            .await
            .expect("empty batch")
            .is_empty()
    );

    let mut asked = vec![
        ids[2],
        ObjectId(9_999_999),
        ids[0],
        ObjectId(u64::MAX),
        ids[2],
    ];
    asked.push(ids[1]);
    let many = store.get_many(&post(), &asked).await.expect("get_many");
    let mut want = ids.clone();
    want.sort();
    assert_eq!(many.iter().map(|o| o.id).collect::<Vec<_>>(), want);
    assert!(
        store
            .get_many(&post(), &[])
            .await
            .expect("empty get_many")
            .is_empty()
    );

    let mut scanned: Vec<ObjectId> = store
        .scan(&post())
        .await
        .expect("scan")
        .iter()
        .map(|o| o.id)
        .collect();
    scanned.sort();
    assert_eq!(scanned, want);
}

/// A duplicate `@unique` value is `UniqueViolation` naming type and field.
pub async fn unique_violation(store: &dyn RhypeStore) {
    let tax = TypeName::from(TAXONOMY_TYPE);
    store
        .create(&tax, fields([("key", s("genre"))]))
        .await
        .expect("first");
    match store.create(&tax, fields([("key", s("genre"))])).await {
        Err(CoreError::UniqueViolation { type_name, field }) => {
            assert_eq!((type_name.as_str(), field.as_str()), (TAXONOMY_TYPE, "key"));
        }
        other => panic!("expected UniqueViolation, got {other:?}"),
    }
}

/// A value of the wrong kind is `TypeMismatch` naming the field.
pub async fn type_mismatch(store: &dyn RhypeStore) {
    match store
        .create(&post(), fields([("title", Value::U32(7))]))
        .await
    {
        Err(CoreError::TypeMismatch { field, .. }) => assert_eq!(field, "title"),
        other => panic!("expected TypeMismatch, got {other:?}"),
    }
}

/// How a top-level JSON null (`Value::Json(Null)`) written to a `Json` field
/// comes back. The adapters legitimately differ here, so the case returns
/// what happened and each test file pins its adapter's answer: the embedded
/// store round-trips it; the remote store refuses the write (its query
/// language has no JSON-null literal), never silently storing `Value::Null`.
/// Either way, a nested null inside a container round-trips.
pub async fn json_null_write(store: &dyn RhypeStore) -> Result<Value, CoreError> {
    let nested = serde_json::json!({"a": null, "b": [null, 1]});
    let id = store
        .create(
            &post(),
            fields([("block_tree", Value::Json(nested.clone()))]),
        )
        .await
        .expect("create with nested nulls");
    let got = store.get(&post(), id).await.expect("get");
    assert_eq!(got.get("block_tree"), Some(&Value::Json(nested)));

    let null = Value::Json(serde_json::Value::Null);
    store
        .update(&post(), id, fields([("block_tree", null)]))
        .await?;
    let got = store.get(&post(), id).await.expect("get");
    Ok(got.get("block_tree").cloned().unwrap_or(Value::Null))
}

/// [`delete_retiring_id`] deletes the object and leaves exactly one fence row, whose id is
/// above every id deleted that way; ids keep rising across types (one counter), so nothing
/// created afterwards takes a deleted id. A second retirement replaces the fence.
pub async fn retired_ids_stay_retired(store: &dyn RhypeStore) {
    let fence_type = TypeName::from(ID_FENCE_TYPE);
    let mut ids = Vec::new();
    for slug in ["fence-a", "fence-b"] {
        ids.push(
            store
                .create(&post(), fields([("slug", s(slug))]))
                .await
                .expect("create"),
        );
    }
    let (older, newest) = (ids[0], ids[1]);

    delete_retiring_id(store, &post(), newest)
        .await
        .expect("retire the newest");
    assert!(matches!(
        store.get(&post(), newest).await,
        Err(CoreError::NotFound { .. })
    ));
    let fences = store.scan(&fence_type).await.expect("scan fences");
    assert_eq!(fences.len(), 1, "one fence row: {fences:?}");
    let first_fence = fences[0].id;
    assert!(
        first_fence.0 > newest.0,
        "the fence is above the deleted id"
    );

    let next = store
        .create(&post(), fields([("slug", s("fence-c"))]))
        .await
        .expect("create after");
    assert!(next.0 > first_fence.0, "ids keep rising across types");

    delete_retiring_id(store, &post(), older)
        .await
        .expect("retire another");
    let fences = store.scan(&fence_type).await.expect("scan fences");
    assert_eq!(fences.len(), 1, "still one fence row: {fences:?}");
    assert!(
        fences[0].id.0 > next.0,
        "the new fence replaced the old one"
    );
}

/// [`delete_all_retiring_ids`] deletes every listed object behind one fence that ends above
/// all of them, skips an id that is already gone, and leaves one fence row.
pub async fn retired_batches_stay_retired(store: &dyn RhypeStore) {
    let fence_type = TypeName::from(ID_FENCE_TYPE);
    let mut ids = Vec::new();
    for slug in ["batch-a", "batch-b", "batch-c"] {
        ids.push(
            store
                .create(&post(), fields([("slug", s(slug))]))
                .await
                .expect("create"),
        );
    }
    // One is already gone, as a cascade earlier in the batch would leave it.
    store
        .delete(&post(), ids[1])
        .await
        .expect("delete one first");

    delete_all_retiring_ids(store, &post(), &ids)
        .await
        .expect("retire the batch");
    for id in &ids {
        assert!(matches!(
            store.get(&post(), *id).await,
            Err(CoreError::NotFound { .. })
        ));
    }
    let fences = store.scan(&fence_type).await.expect("scan fences");
    assert_eq!(fences.len(), 1, "one fence row: {fences:?}");
    assert!(
        ids.iter().all(|id| fences[0].id.0 > id.0),
        "the fence is above every deleted id"
    );

    delete_all_retiring_ids(store, &post(), &[])
        .await
        .expect("an empty batch is a no-op");
    let after = store.scan(&fence_type).await.expect("scan fences");
    assert_eq!(after.len(), 1, "an empty batch raises no fence: {after:?}");
    assert_eq!(after[0].id, fences[0].id, "an empty batch raises no fence");
}
