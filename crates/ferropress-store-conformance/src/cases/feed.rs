//! The change feed: create/update/delete events, type and kind filters,
//! `exclude_origin` never dropping an untagged write, and no events for links.

use std::time::Duration;

use ferropress_core::plugin_caps::PLUGIN_ORIGIN;
use ferropress_core::query::{ChangeKind, Edge, FeedEvent, SubscribeFilter};
use ferropress_core::store::RhypeStore;
use ferropress_core::value::{FieldMap, ObjectId, TypeName};
use ferropress_core::{POST_TYPE, TAXONOMY_TYPE, TERM_TYPE};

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

/// A link or unlink puts no event on the feed, on either side of the
/// relation: rhypedb publishes one (rhypedb#66), and the port's feed carries
/// object writes only (`RhypeStore::subscribe`). So the next event after a
/// link and an unlink is the object update that follows them.
pub async fn links_put_no_event_on_the_feed(store: &dyn RhypeStore) {
    let id = store
        .create(&post(), fields([("slug", s("linked"))]))
        .await
        .expect("create post");
    let term = store
        .create(&TypeName::from(TERM_TYPE), fields([("slug", s("t"))]))
        .await
        .expect("create term");
    let mut feed = store
        .subscribe(SubscribeFilter {
            type_name: None,
            object_id: None,
            kinds: Vec::new(),
            exclude_origin: None,
        })
        .await
        .expect("subscribe");
    let terms = Edge {
        type_name: post(),
        id,
        field: "terms".to_owned(),
    };
    store
        .link(&terms, term, FieldMap::new())
        .await
        .expect("link");
    store.unlink(&terms, term).await.expect("unlink");
    store
        .update(&post(), id, fields([("title", s("Settled"))]))
        .await
        .expect("update");
    match next_event(&mut feed).await {
        FeedEvent::Change(c) => {
            assert_eq!(
                (c.kind, c.type_name.as_str(), c.object_id),
                (ChangeKind::Update, POST_TYPE, id)
            );
            let title = c
                .fields
                .as_ref()
                .and_then(|f| f.get("title"))
                .and_then(|t| t.as_str());
            assert_eq!(
                title,
                Some("Settled"),
                "the first event is the update, not the link"
            );
        }
        other => panic!("expected the update, got {other:?}"),
    }
    assert_quiet(&mut feed, Duration::from_millis(300)).await;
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

/// The head lines the feed up with reads: a write that has returned is at or below the head
/// read after it, the head never goes back, and each change a write publishes carries a
/// version above the head read before the write and at or below the one read after it.
pub async fn head_covers_every_returned_write(store: &dyn RhypeStore) {
    let mut feed = store
        .subscribe(posts_only(Vec::new(), None))
        .await
        .expect("subscribe");
    let before = store.head_version().await.expect("head");
    let id = store
        .create(&post(), fields([("slug", s("headed"))]))
        .await
        .expect("create");
    let after_create = store.head_version().await.expect("head");
    assert!(after_create > before, "a commit moves the head");
    let created = match next_event(&mut feed).await {
        FeedEvent::Change(c) => c,
        other => panic!("expected the create, got {other:?}"),
    };
    assert_eq!(created.object_id, id);
    assert!(
        created.version > before && created.version <= after_create,
        "the create's version {} is above the head before it ({before}) and at or below the \
         head after it ({after_create})",
        created.version
    );

    store
        .update(&post(), id, fields([("title", s("Headed"))]))
        .await
        .expect("update");
    let after_update = store.head_version().await.expect("head");
    match next_event(&mut feed).await {
        FeedEvent::Change(c) => {
            assert!(c.version > created.version && c.version <= after_update);
        }
        other => panic!("expected the update, got {other:?}"),
    }
    assert!(
        store.head_version().await.expect("head") >= after_update,
        "the head never goes back"
    );
}
