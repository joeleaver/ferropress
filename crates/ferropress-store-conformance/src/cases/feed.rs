//! The change feed: create/update/delete events, type and kind filters, and
//! `exclude_origin` never dropping an untagged write.

use std::time::Duration;

use ferropress_core::plugin_caps::PLUGIN_ORIGIN;
use ferropress_core::query::{ChangeKind, FeedEvent, SubscribeFilter};
use ferropress_core::store::RhypeStore;
use ferropress_core::value::{ObjectId, TypeName};
use ferropress_core::{POST_TYPE, TAXONOMY_TYPE};

use crate::{assert_quiet, fields, next_event, s};

fn post() -> TypeName {
    TypeName::from(POST_TYPE)
}

fn posts_only(kinds: Vec<ChangeKind>, exclude_origin: Option<u64>) -> SubscribeFilter {
    SubscribeFilter {
        type_name: Some(post()),
        object_id: None,
        kinds,
        exclude_origin,
    }
}

/// The next event, which must be a change of `kind` to Post `id`.
async fn expect_change(
    feed: &mut futures_util::stream::BoxStream<'static, FeedEvent>,
    kind: ChangeKind,
    id: ObjectId,
) {
    match next_event(feed).await {
        FeedEvent::Change(c) => {
            assert_eq!(
                (c.kind, c.type_name.as_str(), c.object_id),
                (kind, POST_TYPE, id)
            );
            assert_eq!(c.origin, None, "this write was untagged");
        }
        other => panic!("expected a {kind:?} of {id:?}, got {other:?}"),
    }
}

/// Create, update and delete each publish one change, in order; the type
/// filter drops other types' changes.
pub async fn create_update_delete_events(store: &dyn RhypeStore) {
    let mut feed = store
        .subscribe(posts_only(Vec::new(), None))
        .await
        .expect("subscribe");
    // Another type's write must not reach a Post-only feed.
    store
        .create(
            &TypeName::from(TAXONOMY_TYPE),
            fields([("key", s("noise"))]),
        )
        .await
        .expect("taxonomy");

    let id = store
        .create(&post(), fields([("slug", s("watched"))]))
        .await
        .expect("create");
    expect_change(&mut feed, ChangeKind::Create, id).await;

    store
        .update(&post(), id, fields([("title", s("Watched"))]))
        .await
        .expect("update");
    match next_event(&mut feed).await {
        FeedEvent::Change(c) => {
            assert_eq!((c.kind, c.object_id), (ChangeKind::Update, id));
            let title = c
                .fields
                .as_ref()
                .and_then(|f| f.get("title"))
                .and_then(|t| t.as_str());
            assert_eq!(title, Some("Watched"), "an update carries the new fields");
        }
        other => panic!("expected the update, got {other:?}"),
    }

    store.delete(&post(), id).await.expect("delete");
    expect_change(&mut feed, ChangeKind::Delete, id).await;
}

/// A kind filter delivers only the listed kinds.
pub async fn kind_filter(store: &dyn RhypeStore) {
    let mut feed = store
        .subscribe(posts_only(vec![ChangeKind::Delete], None))
        .await
        .expect("subscribe");
    let id = store
        .create(&post(), fields([("slug", s("short-lived"))]))
        .await
        .expect("create");
    store
        .update(&post(), id, fields([("title", s("x"))]))
        .await
        .expect("update");
    store.delete(&post(), id).await.expect("delete");
    expect_change(&mut feed, ChangeKind::Delete, id).await;
    assert_quiet(&mut feed, Duration::from_millis(300)).await;
}

/// `exclude_origin` drops only changes carrying that origin: an untagged
/// write is always delivered.
pub async fn exclude_origin_keeps_untagged_writes(store: &dyn RhypeStore) {
    let mut feed = store
        .subscribe(posts_only(Vec::new(), Some(PLUGIN_ORIGIN)))
        .await
        .expect("subscribe");
    let id = store
        .create(&post(), fields([("slug", s("first-party"))]))
        .await
        .expect("create");
    expect_change(&mut feed, ChangeKind::Create, id).await;
}
