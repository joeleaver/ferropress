//! The media delete guard (`ferropress_core::media_usage`): typed links to `Media` declared
//! `@on_delete(deny)`, and the usage index for the references the schema can't see. Both
//! adapters must refuse the delete with `DeleteDenied`, keep a holder's usage set in one
//! transaction with the holder, and never let a save that uses media and a delete of that
//! media both commit.

use std::collections::BTreeSet;

use serde_json::json;

use ferropress_core::error::CoreError;
use ferropress_core::media_usage::{
    self, HolderKind, MediaRefs, PENDING_PREFIX, UsageError, current_set, row_key,
};
use ferropress_core::query::Edge;
use ferropress_core::store::RhypeStore;
use ferropress_core::txn::{Conflict, RowRef, Transaction};
use ferropress_core::value::{FieldMap, ObjectId, TypeName, Value};
use ferropress_core::{MEDIA_TYPE, MEDIA_USAGE_TYPE, POST_TYPE, USER_TYPE};

use crate::{fields, s};

async fn media(store: &dyn RhypeStore, uuid: &str) -> ObjectId {
    store
        .create(
            &TypeName::from(MEDIA_TYPE),
            fields([
                ("uuid", s(&tok(uuid))),
                ("blob_key", s(&format!("media/{}", tok(uuid)))),
            ]),
        )
        .await
        .expect("create media")
}

/// A media reference token (hex, as `is_media_token` requires) standing for `name`.
fn tok(name: &str) -> String {
    name.bytes().map(|b| format!("{b:02x}")).collect()
}

fn body_with_image(uuid: Option<&str>) -> FieldMap {
    let blocks = match uuid {
        Some(u) => json!([{"uid": "b", "kind": {"type": "image", "media": tok(u), "alt": ""}}]),
        None => json!([]),
    };
    fields([(
        "block_tree",
        Value::Json(json!({"schema_version": 1, "blocks": blocks})),
    )])
}

async fn post(store: &dyn RhypeStore, slug: &str) -> ObjectId {
    store
        .create(&TypeName::from(POST_TYPE), fields([("slug", s(slug))]))
        .await
        .expect("create post")
}

/// The media the usage set under `key` lists, or `None` without a set.
async fn listed(store: &dyn RhypeStore, key: &str) -> Option<BTreeSet<ObjectId>> {
    let set = current_set(store, key).await.expect("read set")?;
    Some(
        store
            .get_links(&Edge {
                type_name: TypeName::from(MEDIA_USAGE_TYPE),
                id: set,
                field: "media".to_owned(),
            })
            .await
            .expect("set links")
            .into_iter()
            .map(|(id, _)| id)
            .collect(),
    )
}

fn assert_denied(result: Result<(), CoreError>, by_type: &str, by_field: &str) {
    match result {
        Err(CoreError::DeleteDenied {
            type_name,
            by_type: t,
            by_field: f,
            ..
        }) if type_name == MEDIA_TYPE && t == by_type && f == by_field => {}
        other => panic!("expected DeleteDenied by {by_type}.{by_field}, got {other:?}"),
    }
}

async fn delete_media(store: &dyn RhypeStore, id: ObjectId) -> Result<(), CoreError> {
    store.delete(&TypeName::from(MEDIA_TYPE), id).await
}

/// A featured image or an avatar blocks the media's delete with `DeleteDenied`; once the
/// link is gone, the delete goes through.
pub async fn typed_media_links_deny_the_delete(store: &dyn RhypeStore) {
    let pic = media(store, "mu-typed-pic").await;
    let p = post(store, "mu-typed-post").await;
    let featured = Edge {
        type_name: TypeName::from(POST_TYPE),
        id: p,
        field: "featured_media".to_owned(),
    };
    store.link(&featured, pic, FieldMap::new()).await.unwrap();
    assert_denied(delete_media(store, pic).await, POST_TYPE, "featured_media");
    store.unlink(&featured, pic).await.unwrap();

    let user = store
        .create(
            &TypeName::from(USER_TYPE),
            fields([("slug", s("mu-typed-u"))]),
        )
        .await
        .unwrap();
    let avatar = Edge {
        type_name: TypeName::from(USER_TYPE),
        id: user,
        field: "avatar_media".to_owned(),
    };
    store.link(&avatar, pic, FieldMap::new()).await.unwrap();
    assert_denied(delete_media(store, pic).await, USER_TYPE, "avatar_media");
    store.unlink(&avatar, pic).await.unwrap();

    delete_media(store, pic)
        .await
        .expect("unused media deletes");
}

/// A save that adds an image indexes it in the same commit, so the delete is refused; a
/// save that removes it releases it; deleting the post drops its usage set.
pub async fn a_holder_write_keeps_its_usage_set(store: &dyn RhypeStore) {
    let pic = media(store, "mu-keep-pic").await;
    let p = post(store, "mu-keep-post").await;
    let key = row_key(HolderKind::Post, p);

    media_usage::update_holder(
        store,
        HolderKind::Post,
        p,
        body_with_image(Some("mu-keep-pic")),
        MediaRefs::of_content,
    )
    .await
    .expect("save");
    assert_eq!(listed(store, &key).await, Some(BTreeSet::from([pic])));
    assert_denied(delete_media(store, pic).await, MEDIA_USAGE_TYPE, "media");

    media_usage::update_holder(
        store,
        HolderKind::Post,
        p,
        body_with_image(None),
        MediaRefs::of_content,
    )
    .await
    .expect("save without it");
    assert_eq!(listed(store, &key).await, Some(BTreeSet::new()));

    let other = media(store, "mu-keep-other").await;
    media_usage::update_holder(
        store,
        HolderKind::Post,
        p,
        body_with_image(Some("mu-keep-other")),
        MediaRefs::of_content,
    )
    .await
    .unwrap();
    store.delete(&TypeName::from(POST_TYPE), p).await.unwrap();
    assert_eq!(
        listed(store, &key).await,
        None,
        "the set went with its post"
    );
    delete_media(store, pic).await.expect("released");
    delete_media(store, other)
        .await
        .expect("released by the post's delete");
}

/// A holder created with media gets its set under its final key (the pending key is
/// renamed), and the media is protected from the commit on.
pub async fn a_created_holder_gets_its_set(store: &dyn RhypeStore) {
    let pic = media(store, "mu-create-pic").await;
    let mut row = body_with_image(Some("mu-create-pic"));
    row.insert("slug".to_owned(), s("mu-create-post"));
    let p = media_usage::create_holder(store, HolderKind::Post, row, MediaRefs::of_content)
        .await
        .expect("create");
    assert_eq!(
        listed(store, &row_key(HolderKind::Post, p)).await,
        Some(BTreeSet::from([pic]))
    );
    let pending = store
        .scan(&TypeName::from(MEDIA_USAGE_TYPE))
        .await
        .unwrap()
        .into_iter()
        .filter(|set| {
            matches!(set.get("holder"), Some(Value::String(k)) if k.starts_with(PENDING_PREFIX))
        })
        .count();
    assert_eq!(pending, 0, "no pending set is left");
    assert_denied(delete_media(store, pic).await, MEDIA_USAGE_TYPE, "media");
}

/// A save may not add a reference to media that does not exist; nothing is written.
pub async fn adding_missing_media_writes_nothing(store: &dyn RhypeStore) {
    let p = post(store, "mu-missing-post").await;
    match media_usage::update_holder(
        store,
        HolderKind::Post,
        p,
        body_with_image(Some("mu-no-such-pic")),
        MediaRefs::of_content,
    )
    .await
    {
        Err(UsageError::Missing(refs)) => assert!(refs.uuids.contains(&tok("mu-no-such-pic"))),
        other => panic!("expected Missing, got {other:?}"),
    }
    let row = store.get(&TypeName::from(POST_TYPE), p).await.unwrap();
    assert!(row.get("block_tree").is_none(), "the post is unchanged");
    assert_eq!(listed(store, &row_key(HolderKind::Post, p)).await, None);
}

/// A write built on a usage set another write has since replaced fails with a conflict
/// rather than leave two sets, or a set that no longer matches the post.
pub async fn a_write_on_a_replaced_set_conflicts(store: &dyn RhypeStore) {
    let pic = media(store, "mu-stale-pic").await;
    let p = post(store, "mu-stale-post").await;
    let key = row_key(HolderKind::Post, p);
    media_usage::update_holder(
        store,
        HolderKind::Post,
        p,
        body_with_image(Some("mu-stale-pic")),
        MediaRefs::of_content,
    )
    .await
    .unwrap();
    let stale = current_set(store, &key).await.unwrap();

    // Another write replaces the set.
    media_usage::update_holder(
        store,
        HolderKind::Post,
        p,
        body_with_image(None),
        MediaRefs::of_content,
    )
    .await
    .unwrap();

    let mut txn = Transaction::new();
    txn.update(POST_TYPE, p, body_with_image(Some("mu-stale-pic")));
    media_usage::stage_replace(
        &mut txn,
        HolderKind::Post,
        &key,
        RowRef::Existing(p),
        stale,
        &BTreeSet::from([pic]),
    );
    match store.transaction(txn).await {
        Err(CoreError::Conflict(Conflict::Guard { .. })) => {}
        other => panic!("expected a guard conflict, got {other:?}"),
    }
    assert_eq!(listed(store, &key).await, Some(BTreeSet::new()));
}

/// The boot reconcile indexes content written before the index existed, rewrites a set that
/// lists the wrong media, and settles a pending set a crash left; a second run writes
/// nothing.
pub async fn reconcile_backfills_and_settles(store: &dyn RhypeStore) {
    let pic = media(store, "mu-rec-pic").await;
    let mut legacy = body_with_image(Some("mu-rec-pic"));
    legacy.insert("slug".to_owned(), s("mu-rec-post"));
    let p = store
        .create(&TypeName::from(POST_TYPE), legacy)
        .await
        .unwrap();
    // A pending set whose rename never happened, for another post.
    let q = post(store, "mu-rec-q").await;
    let mut txn = Transaction::new();
    media_usage::stage_replace(
        &mut txn,
        HolderKind::Post,
        &format!("{PENDING_PREFIX}crashed"),
        RowRef::Existing(q),
        None,
        &BTreeSet::from([pic]),
    );
    store.transaction(txn).await.unwrap();

    let report = media_usage::reconcile_all(store, |kind, f| match kind {
        HolderKind::Post | HolderKind::Page => MediaRefs::of_content(f),
        _ => MediaRefs::default(),
    })
    .await
    .expect("reconcile");
    assert!(report.rewritten >= 1, "{report:?}");
    assert!(report.pending_settled >= 1, "{report:?}");
    assert_eq!(
        listed(store, &row_key(HolderKind::Post, p)).await,
        Some(BTreeSet::from([pic]))
    );
    assert_eq!(
        listed(store, &format!("{PENDING_PREFIX}crashed")).await,
        None
    );
    assert_eq!(
        listed(store, &row_key(HolderKind::Post, q)).await,
        None,
        "q uses nothing, so it needs no set"
    );
    assert_denied(delete_media(store, pic).await, MEDIA_USAGE_TYPE, "media");
}

/// A save adding an image (through the index) or a featured image (a typed link), raced
/// against a delete of that image many times with the delete started at different points
/// of the save: they never both succeed, and the outcome is always consistent (a saved
/// reference is indexed and its media exists; a deleted image was never saved).
pub async fn a_save_and_a_delete_never_both_win(store: &dyn RhypeStore) {
    const RUNS: usize = 120;
    let p = post(store, "mu-race-post").await;
    let key = row_key(HolderKind::Post, p);
    let featured = Edge {
        type_name: TypeName::from(POST_TYPE),
        id: p,
        field: "featured_media".to_owned(),
    };
    let (mut saved, mut deleted) = (0, 0);
    for run in 0..RUNS {
        let uuid = format!("mu-race-{run}");
        let pic = media(store, &uuid).await;
        let typed = run % 2 == 1;
        let save = async {
            if typed {
                store
                    .link(&featured, pic, FieldMap::new())
                    .await
                    .map_err(UsageError::Store)
            } else {
                media_usage::update_holder(
                    store,
                    HolderKind::Post,
                    p,
                    body_with_image(Some(&uuid)),
                    MediaRefs::of_content,
                )
                .await
            }
        };
        let delete = async {
            for _ in 0..(run / 2) % 7 {
                tokio::task::yield_now().await;
            }
            delete_media(store, pic).await
        };
        let (save, delete) = tokio::join!(save, delete);
        match (&save, &delete) {
            (Ok(()), Err(CoreError::DeleteDenied { .. })) => {
                saved += 1;
                store.get(&TypeName::from(MEDIA_TYPE), pic).await.unwrap();
                if typed {
                    store.unlink(&featured, pic).await.unwrap();
                } else {
                    assert_eq!(listed(store, &key).await, Some(BTreeSet::from([pic])));
                }
            }
            (Err(UsageError::Missing(_)), Ok(())) => deleted += 1,
            (Err(UsageError::Store(CoreError::NotFound { .. })), Ok(())) if typed => deleted += 1,
            _ => panic!("run {run}: save {save:?}, delete {delete:?}"),
        }
        // Release the image for the next run.
        if !typed {
            media_usage::update_holder(
                store,
                HolderKind::Post,
                p,
                body_with_image(None),
                MediaRefs::of_content,
            )
            .await
            .unwrap();
        }
    }
    assert_eq!(saved + deleted, RUNS);
}

/// The interleaving the index exists for, made deterministic: a save resolves its image,
/// the image is deleted (nothing references it yet), then the save commits. The commit
/// fails as a lost race (`lost_race`) and writes nothing, so the save reads again and
/// finds the image gone; it never commits a reference to deleted media.
pub async fn a_delete_between_resolve_and_commit_fails_the_save(store: &dyn RhypeStore) {
    let pic = media(store, "mu-between-pic").await;
    let p = post(store, "mu-between-post").await;
    let key = row_key(HolderKind::Post, p);
    let mut txn = Transaction::new();
    txn.update(POST_TYPE, p, body_with_image(Some("mu-between-pic")));
    media_usage::stage_replace(
        &mut txn,
        HolderKind::Post,
        &key,
        RowRef::Existing(p),
        None,
        &BTreeSet::from([pic]),
    );
    delete_media(store, pic).await.expect("nothing uses it yet");
    match store.transaction(txn).await {
        Err(e) if media_usage::lost_race(&e) => {}
        other => panic!("expected a lost race, got {other:?}"),
    }
    let row = store.get(&TypeName::from(POST_TYPE), p).await.unwrap();
    assert!(row.get("block_tree").is_none(), "the post is unchanged");
    assert_eq!(listed(store, &key).await, None);
    match media_usage::update_holder(
        store,
        HolderKind::Post,
        p,
        body_with_image(Some("mu-between-pic")),
        MediaRefs::of_content,
    )
    .await
    {
        Err(UsageError::Missing(_)) => {}
        other => panic!("expected Missing on the retry, got {other:?}"),
    }
}
