//! Links inside a guarded transaction (`Transaction::link`): a link commits
//! with the rows around it, either end may be a row the same transaction
//! creates, a link to a missing row writes nothing, and one that names no
//! earlier create is refused before anything is sent.
//!
//! The cases use `Revision.author` (a to-one relation to `User`), the shape
//! of the theme records' `author` links.

use ferropress_core::error::CoreError;
use ferropress_core::query::Edge;
use ferropress_core::store::RhypeStore;
use ferropress_core::txn::{RowRef, Transaction};
use ferropress_core::value::{ObjectId, TypeName, Value};
use ferropress_core::{REVISION_TYPE, USER_TYPE};

use crate::{fields, s};

async fn user(store: &dyn RhypeStore, slug: &str) -> ObjectId {
    store
        .create(&TypeName::from(USER_TYPE), fields([("slug", s(slug))]))
        .await
        .expect("create user")
}

/// The ids `Revision(id).author` links to.
async fn author_of(store: &dyn RhypeStore, id: ObjectId) -> Vec<ObjectId> {
    store
        .get_links(&Edge {
            type_name: TypeName::from(REVISION_TYPE),
            id,
            field: "author".to_owned(),
        })
        .await
        .expect("get_links")
        .into_iter()
        .map(|(target, _)| target)
        .collect()
}

/// The revisions whose title is `title` (`title` is not indexed, so scan).
async fn revisions_titled(store: &dyn RhypeStore, title: &str) -> Vec<ObjectId> {
    store
        .scan(&TypeName::from(REVISION_TYPE))
        .await
        .expect("scan revisions")
        .into_iter()
        .filter(|o| o.fields.get("title") == Some(&Value::String(title.to_owned())))
        .map(|o| o.id)
        .collect()
}

/// A link from a created row to an existing one, and from an existing row to
/// a created one, both commit with the creates; the created ids come back for
/// the creates only.
pub async fn links_commit_with_the_rows_they_tie(store: &dyn RhypeStore) {
    let ann = user(store, "txnlink-ann").await;
    let old = store
        .create(
            &TypeName::from(REVISION_TYPE),
            fields([("title", s("txnlink.old"))]),
        )
        .await
        .expect("create revision");

    let mut tx = Transaction::new();
    let rev = tx.create_row(REVISION_TYPE, fields([("title", s("txnlink.new"))]));
    tx.link(REVISION_TYPE, rev, "author", ann);
    let bob = tx.create_row(USER_TYPE, fields([("slug", s("txnlink-bob"))]));
    tx.link(REVISION_TYPE, old, "author", bob);
    let done = store.transaction(tx).await.expect("commit");

    assert_eq!(done.created.len(), 2, "one id per create, none per link");
    let (new_rev, bob) = (done.created[0], done.created[1]);
    assert_eq!(author_of(store, new_rev).await, vec![ann]);
    assert_eq!(author_of(store, old).await, vec![bob]);
}

/// A link to a row that does not exist fails the transaction, and the create
/// before it is not written.
pub async fn a_link_to_a_missing_row_writes_nothing(store: &dyn RhypeStore) {
    let mut tx = Transaction::new();
    let rev = tx.create_row(REVISION_TYPE, fields([("title", s("txnlink.orphan"))]));
    tx.link(REVISION_TYPE, rev, "author", ObjectId(u64::from(u32::MAX)));
    match store.transaction(tx).await {
        Err(CoreError::NotFound { .. }) => {}
        other => panic!("expected NotFound, got {other:?}"),
    }
    assert!(
        revisions_titled(store, "txnlink.orphan").await.is_empty(),
        "the create rolled back"
    );
}

/// A link naming a created row that is not an earlier create of its own
/// transaction is refused as `Validation`, and nothing is written.
pub async fn a_link_naming_no_earlier_create_is_refused(store: &dyn RhypeStore) {
    let ann = user(store, "txnlink-cy").await;
    let mut tx = Transaction::new();
    tx.create(REVISION_TYPE, fields([("title", s("txnlink.refused"))]));
    tx.link(REVISION_TYPE, RowRef::Created { op: 1 }, "author", ann);
    assert!(matches!(
        store.transaction(tx).await,
        Err(CoreError::Validation(_))
    ));
    assert!(revisions_titled(store, "txnlink.refused").await.is_empty());
}

/// A link from a missing source row fails the transaction with `NotFound`, and a link
/// through a field that is not a relation is refused as `Store`; nothing is written
/// either way.
pub async fn a_bad_link_writes_nothing(store: &dyn RhypeStore) {
    let ann = user(store, "txnlink-dee").await;

    let mut tx = Transaction::new();
    tx.create(REVISION_TYPE, fields([("title", s("txnlink.nosource"))]));
    tx.link(REVISION_TYPE, ObjectId(u64::from(u32::MAX)), "author", ann);
    match store.transaction(tx).await {
        Err(CoreError::NotFound { .. }) => {}
        other => panic!("expected NotFound, got {other:?}"),
    }
    assert!(revisions_titled(store, "txnlink.nosource").await.is_empty());

    let mut tx = Transaction::new();
    let rev = tx.create_row(REVISION_TYPE, fields([("title", s("txnlink.badfield"))]));
    tx.link(REVISION_TYPE, rev, "title", ann);
    match store.transaction(tx).await {
        Err(CoreError::Store(_)) => {}
        other => panic!("expected Store, got {other:?}"),
    }
    assert!(revisions_titled(store, "txnlink.badfield").await.is_empty());
}
