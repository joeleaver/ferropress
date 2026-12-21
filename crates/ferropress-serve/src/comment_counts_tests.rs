//! The approved-comment counts: what counts, how each feed change moves them, the seed, and
//! forgetting a deleted entry. The served pages are tested in `tests::comment_counts`.

use std::collections::HashMap;

use ferropress_core::Status;
use ferropress_store_embedded::EmbeddedStore;

use super::*;

fn store() -> Arc<dyn RhypeStore> {
    Arc::new(EmbeddedStore::open_in_memory().expect("open in-memory store"))
}

/// A published entry of `type_name` at `slug`.
async fn seed_entry(store: &Arc<dyn RhypeStore>, type_name: &str, slug: &str) -> ObjectId {
    let mut fields: HashMap<String, Value> = HashMap::new();
    let key = if type_name == PAGE_TYPE {
        "path"
    } else {
        "slug"
    };
    fields.insert(key.to_owned(), Value::String(slug.to_owned()));
    if type_name == PAGE_TYPE {
        fields.insert("slug".to_owned(), Value::String(slug.to_owned()));
    }
    fields.insert("title".to_owned(), Value::String(slug.to_owned()));
    fields.insert(
        "status".to_owned(),
        Value::String(Status::Published.as_str().to_owned()),
    );
    store
        .create(&TypeName::from(type_name), fields)
        .await
        .expect("seed entry")
}

/// A comment in `status` on the entry `field` (`post` or `page`) names, linked inline in the
/// same write, as every comment writer does. `parent` makes it a reply.
async fn seed_comment(
    store: &Arc<dyn RhypeStore>,
    field: &str,
    on: ObjectId,
    status: CommentStatus,
    parent: Option<ObjectId>,
) -> ObjectId {
    let mut c: HashMap<String, Value> = HashMap::new();
    c.insert(
        "status".to_owned(),
        Value::String(status.as_str().to_owned()),
    );
    c.insert("body".to_owned(), Value::String("<p>Hi.</p>".to_owned()));
    c.insert("plaintext".to_owned(), Value::String("Hi.".to_owned()));
    c.insert("author_name".to_owned(), Value::String("A".to_owned()));
    c.insert("created_at".to_owned(), Value::DateTime(1_767_225_600_000));
    c.insert("meta".to_owned(), Value::Json(serde_json::json!({})));
    c.insert(field.to_owned(), Value::U64(on.0));
    if let Some(parent) = parent {
        c.insert("parent".to_owned(), Value::U64(parent.0));
    }
    store
        .create(&TypeName::from(COMMENT_TYPE), c)
        .await
        .expect("seed comment")
}

/// A feed change for comment `id`, carrying `status` as the snapshot does (`None` on a
/// delete with no fields).
fn comment_change(kind: ChangeKind, id: ObjectId, status: Option<CommentStatus>) -> Change {
    Change {
        version: 1,
        kind,
        type_name: TypeName::from(COMMENT_TYPE),
        object_id: id,
        fields: status.map(|s| serde_json::json!({ "status": s.as_str() })),
        origin: None,
    }
}

#[test]
fn a_comment_counts_only_while_approved() {
    let mut ledger = CommentLedger::default();
    let on = |approved| {
        Some(Seen {
            entry: Entry::Post(7),
            approved,
        })
    };
    assert!(
        !ledger.record(1, on(false)),
        "a pending comment moves nothing"
    );
    assert_eq!(ledger.counts().post(7), 0);
    assert!(ledger.record(1, on(true)), "approving it counts it");
    assert!(
        !ledger.record(1, on(true)),
        "an edit of an approved one moves nothing"
    );
    assert!(ledger.record(2, on(true)));
    assert_eq!(ledger.counts().post(7), 2);
    assert!(
        ledger.record(1, on(false)),
        "unapproving (or spam, or trash) uncounts it"
    );
    assert_eq!(ledger.counts().post(7), 1);
    assert!(
        ledger.record(2, None),
        "deleting an approved one uncounts it"
    );
    assert_eq!(ledger.counts().post(7), 0);
    assert!(
        !ledger.record(1, None),
        "deleting a pending one moves nothing"
    );
    assert!(
        !ledger.record(9, None),
        "deleting one never seen moves nothing"
    );
    assert_eq!(
        ledger.counts(),
        &CommentCounts::default(),
        "nothing left over"
    );
}

#[test]
fn a_post_and_a_page_with_the_same_id_count_apart() {
    let mut ledger = CommentLedger::default();
    let seen = |entry| {
        Some(Seen {
            entry,
            approved: true,
        })
    };
    ledger.record(1, seen(Entry::Post(3)));
    ledger.record(2, seen(Entry::Page(3)));
    ledger.record(3, seen(Entry::Page(3)));
    assert_eq!(ledger.counts().post(3), 1);
    assert_eq!(ledger.counts().page(3), 2);
    assert_eq!(ledger.counts().of(true, 3), 1);
    assert_eq!(ledger.counts().of(false, 3), 2);
    assert_eq!(ledger.counts().post(4), 0, "an entry with none reads zero");
}

#[tokio::test]
async fn the_seed_counts_approved_comments_and_replies_only() {
    let store = store();
    let post = seed_entry(&store, POST_TYPE, "p").await;
    let page = seed_entry(&store, PAGE_TYPE, "about").await;
    let first = seed_comment(&store, "post", post, CommentStatus::Approved, None).await;
    seed_comment(&store, "post", post, CommentStatus::Approved, Some(first)).await;
    for status in [
        CommentStatus::Pending,
        CommentStatus::Spam,
        CommentStatus::Trash,
    ] {
        seed_comment(&store, "post", post, status, None).await;
    }
    seed_comment(&store, "page", page, CommentStatus::Approved, None).await;

    let ledger = load_comment_counts(&store).await.expect("seed");
    assert_eq!(ledger.counts().post(post.0), 2, "the reply counts");
    assert_eq!(ledger.counts().page(page.0), 1);

    // Every comment is remembered, so approving a pending one later needs no store read.
    let handle = CommentCountsHandle::new(ledger);
    assert_eq!(handle.current().post(post.0), 2);
}

#[tokio::test]
async fn feed_changes_move_the_count_of_the_comments_entry() {
    let store = store();
    let post = seed_entry(&store, POST_TYPE, "p").await;
    let handle = CommentCountsHandle::default();

    // A new pending comment: its entry is read once, and nothing is counted.
    let id = seed_comment(&store, "post", post, CommentStatus::Pending, None).await;
    let before = handle.current();
    handle
        .apply_comment_change(
            &store,
            &comment_change(ChangeKind::Create, id, Some(CommentStatus::Pending)),
        )
        .await
        .unwrap();
    assert_eq!(handle.current().post(post.0), 0);
    assert!(
        Arc::ptr_eq(&before, &handle.current()),
        "a change that moves no count publishes nothing"
    );

    // Approved, unapproved, spammed, approved again, then deleted.
    for (status, want) in [
        (CommentStatus::Approved, 1),
        (CommentStatus::Pending, 0),
        (CommentStatus::Spam, 0),
        (CommentStatus::Approved, 1),
    ] {
        handle
            .apply_comment_change(
                &store,
                &comment_change(ChangeKind::Update, id, Some(status)),
            )
            .await
            .unwrap();
        assert_eq!(handle.current().post(post.0), want, "after {status:?}");
    }
    store
        .delete(&TypeName::from(COMMENT_TYPE), id)
        .await
        .unwrap();
    handle
        .apply_comment_change(
            &store,
            &comment_change(ChangeKind::Delete, id, Some(CommentStatus::Approved)),
        )
        .await
        .unwrap();
    assert_eq!(handle.current().post(post.0), 0, "deleting it uncounts it");
}

#[tokio::test]
async fn an_update_to_a_comment_never_seen_reads_its_entry() {
    let store = store();
    let post = seed_entry(&store, POST_TYPE, "p").await;
    let id = seed_comment(&store, "post", post, CommentStatus::Pending, None).await;
    // The handle never saw the create (seeded before it, say): the approval finds its entry.
    let handle = CommentCountsHandle::default();
    handle
        .apply_comment_change(
            &store,
            &comment_change(ChangeKind::Update, id, Some(CommentStatus::Approved)),
        )
        .await
        .unwrap();
    assert_eq!(handle.current().post(post.0), 1);
}

#[tokio::test]
async fn a_comment_deleted_before_its_create_is_applied_counts_nothing() {
    let store = store();
    let post = seed_entry(&store, POST_TYPE, "p").await;
    let handle = CommentCountsHandle::default();
    let id = seed_comment(&store, "post", post, CommentStatus::Approved, None).await;
    store
        .delete(&TypeName::from(COMMENT_TYPE), id)
        .await
        .unwrap();

    // The loop reaches the create only now: the comment is gone, so it is on nothing.
    for change in [
        comment_change(ChangeKind::Create, id, Some(CommentStatus::Approved)),
        comment_change(ChangeKind::Delete, id, Some(CommentStatus::Approved)),
    ] {
        handle.apply_comment_change(&store, &change).await.unwrap();
        assert_eq!(handle.current().post(post.0), 0);
    }
}

#[tokio::test]
async fn deleting_an_entry_forgets_its_comments() {
    let store = store();
    let post = seed_entry(&store, POST_TYPE, "p").await;
    let other = seed_entry(&store, POST_TYPE, "q").await;
    let mine = seed_comment(&store, "post", post, CommentStatus::Approved, None).await;
    seed_comment(&store, "post", other, CommentStatus::Approved, None).await;
    let handle = CommentCountsHandle::new(load_comment_counts(&store).await.unwrap());

    let entry_change = |kind, id| Change {
        version: 2,
        kind,
        type_name: TypeName::from(POST_TYPE),
        object_id: id,
        fields: None,
        origin: None,
    };
    handle.forget_entry(&entry_change(ChangeKind::Update, post));
    assert_eq!(handle.current().post(post.0), 1, "only a delete forgets");

    handle.forget_entry(&entry_change(ChangeKind::Delete, post));
    assert_eq!(handle.current().post(post.0), 0);
    assert_eq!(
        handle.current().post(other.0),
        1,
        "other entries keep theirs"
    );
    // The cascaded comment delete, if the feed reports one, finds nothing left to undo.
    handle
        .apply_comment_change(&store, &comment_change(ChangeKind::Delete, mine, None))
        .await
        .unwrap();
    assert_eq!(handle.current().post(other.0), 1);
}

#[tokio::test]
async fn a_change_to_another_type_is_ignored() {
    let store = store();
    let handle = CommentCountsHandle::default();
    let change = Change {
        version: 1,
        kind: ChangeKind::Create,
        type_name: TypeName::from(POST_TYPE),
        object_id: ObjectId(1),
        fields: Some(serde_json::json!({ "status": "approved" })),
        origin: None,
    };
    handle.apply_comment_change(&store, &change).await.unwrap();
    assert_eq!(handle.current().as_ref(), &CommentCounts::default());
}
