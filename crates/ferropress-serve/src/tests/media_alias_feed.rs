//! The live media-alias table keeps up with the store however far behind the regen loop is.
//!
//! An importer writes thousands of aliases right after hundreds of posts, so the regen loop
//! is busy with the posts' cache work when the aliases arrive. Each alias must still be
//! served as soon as it is committed: no render bakes the alias table, so nothing about it
//! has to wait for the cache.

use std::sync::atomic::Ordering;
use std::time::Duration;

use ferropress_core::query::FeedEvent;
use ferropress_core::txn::Transaction;
use ferropress_core::{MEDIA_ALIAS_TYPE, MEDIA_TYPE};
use tokio_stream::wrappers::UnboundedReceiverStream;

use super::counting_store::CountingStore;
use super::redirect_feed::WedgedBlobs;
use super::*;
use crate::{MediaAliasHandle, RegenFeed, ResyncBackoff};

const TOKEN: &str = "018f3c2a-7b19-7c44-9e0d-2a1f6b8e5d90";

async fn seed_media(store: &Arc<dyn RhypeStore>, token: &str) -> ObjectId {
    let mut fields: HashMap<String, Value> = HashMap::new();
    fields.insert("uuid".to_owned(), Value::String(token.to_owned()));
    fields.insert(
        "blob_key".to_owned(),
        Value::String(format!("media/{token}.png")),
    );
    store
        .create(&TypeName::from(MEDIA_TYPE), fields)
        .await
        .expect("seeding a media item must succeed")
}

/// Write `paths` as aliases of `media`, in one transaction, as the admin API does.
async fn seed_aliases(store: &Arc<dyn RhypeStore>, media: ObjectId, paths: &[&str]) {
    let mut txn = Transaction::new();
    for path in paths {
        let mut fields: HashMap<String, Value> = HashMap::new();
        fields.insert("path".to_owned(), Value::String((*path).to_owned()));
        let row = txn.create_row(MEDIA_ALIAS_TYPE, fields);
        txn.link(MEDIA_ALIAS_TYPE, row, "media", media);
    }
    store
        .transaction(txn)
        .await
        .expect("seeding aliases must succeed");
}

/// Wait (up to ten seconds) for `handle`'s answer for `path` to be `want`.
async fn answers_soon(handle: &MediaAliasHandle, path: &str, want: Option<&str>) -> bool {
    for _ in 0..2000 {
        if handle.lookup(path).as_deref() == want {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    false
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_alias_is_served_while_the_regen_loop_is_still_on_earlier_changes() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (store, inner, _theme) = boot(dir.path());
    let wedge = WedgedBlobs::new(inner);
    let blobs: Arc<dyn BlobStore> = wedge.clone();
    let aliases = MediaAliasHandle::default();
    let engine = Arc::new(
        ServeEngine::new(Arc::clone(&store), blobs, Arc::new(NoCustomBlocks))
            .with_media_aliases(aliases.clone()),
    );
    let feed = engine.start_regen().await.expect("start the regen loop");
    let regen = tokio::spawn({
        let engine = Arc::clone(&engine);
        async move { engine.run_regen(feed).await }
    });

    // A post is published and the loop starts on its cache work, which does not finish:
    // the loop is now behind the store, as after an importer's burst of posts.
    wedge.wedged.send_replace(true);
    seed_post(&store, "hello", Status::Published).await;
    wedge.parked.notified().await;

    // The item and its old paths, committed now, are served now.
    let media = seed_media(&store, TOKEN).await;
    seed_aliases(
        &store,
        media,
        &[
            "/wp-content/uploads/2016/06/photo.jpg",
            "/wp-content/uploads/2016/06/photo-300x200.jpg",
        ],
    )
    .await;
    let url = format!("/media/{TOKEN}");
    for path in [
        "/wp-content/uploads/2016/06/photo.jpg",
        "/wp-content/uploads/2016/06/photo-300x200.jpg",
    ] {
        assert!(
            answers_soon(&aliases, path, Some(&url)).await,
            "{path} must not wait for the regen loop's cache work"
        );
    }

    // Deleting the item drops its paths, still with the loop wedged.
    store
        .delete(&TypeName::from(MEDIA_TYPE), media)
        .await
        .expect("delete the item");
    assert!(
        answers_soon(&aliases, "/wp-content/uploads/2016/06/photo.jpg", None).await,
        "a deleted item's old paths must stop answering"
    );
    assert!(aliases.is_empty());

    wedge.wedged.send_replace(false);
    regen.abort();
}

/// The id of the alias row at `path`, read from `store` (pass a counting store's uncounted
/// inner store: this is the test's own read, not the follower's).
async fn alias_row(store: &Arc<dyn RhypeStore>, path: &str) -> ObjectId {
    store
        .scan(&TypeName::from(MEDIA_ALIAS_TYPE))
        .await
        .expect("read the alias rows")
        .into_iter()
        .find(|r| r.get("path") == Some(&Value::String(path.to_owned())))
        .expect("the alias row")
        .id
}

/// A `Media` delete on its own drops every path of the item, even before (or without) the
/// cascaded `MediaAlias` deletes: the table never serves a 301 to a deleted item's URL.
#[tokio::test]
async fn a_media_delete_alone_drops_the_items_paths() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (store, _blobs, _theme) = boot(dir.path());
    let media = seed_media(&store, TOKEN).await;
    let other = seed_media(&store, "018f3c2a-7b19-7c44-9e0d-2a1f6b8e5d91").await;
    seed_aliases(&store, media, &["/a.jpg", "/a-150x150.jpg"]).await;
    seed_aliases(&store, other, &["/b.jpg"]).await;
    let aliases = MediaAliasHandle::new(
        crate::load_media_aliases(&store)
            .await
            .expect("load the table"),
    );
    assert_eq!(aliases.len(), 3);

    let followed = aliases
        .apply_change(
            &store,
            &Change {
                version: 1,
                kind: ChangeKind::Delete,
                type_name: TypeName::from(MEDIA_TYPE),
                object_id: media,
                fields: None,
                origin: None,
            },
        )
        .await
        .expect("apply the delete");
    assert!(followed);
    assert_eq!(aliases.lookup("/a.jpg"), None);
    assert_eq!(aliases.lookup("/a-150x150.jpg"), None);
    assert!(
        aliases.lookup("/b.jpg").is_some(),
        "another item's path is kept"
    );
}

/// A gap report rebuilds the table from the store (one scan), folding in every change
/// already queued; changes after it are applied in place, with no further scan.
#[tokio::test]
async fn a_gap_rebuilds_the_table_and_later_changes_apply_in_place() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (inner, _blobs, _theme) = boot(dir.path());
    let counting = Arc::new(CountingStore {
        inner,
        writes: Default::default(),
        scans: Default::default(),
        id_reads: Default::default(),
    });
    let store: Arc<dyn RhypeStore> = counting.clone();
    let media = seed_media(&store, TOKEN).await;
    seed_aliases(&store, media, &["/a.jpg", "/b.jpg"]).await;

    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    tx.send(FeedEvent::Resync {
        reason: "test gap".to_owned(),
    })
    .expect("queue the gap");
    // A stale delete of `/a.jpg`'s row, queued behind the gap: the rebuild reads the store,
    // where the row still exists, so folding it in keeps `/a.jpg`. Applied in place after
    // the rebuild instead, it would drop the path.
    let a_row = alias_row(&counting.inner, "/a.jpg").await;
    tx.send(FeedEvent::Change(Change {
        version: 1,
        kind: ChangeKind::Delete,
        type_name: TypeName::from(MEDIA_ALIAS_TYPE),
        object_id: a_row,
        fields: None,
        origin: None,
    }))
    .expect("queue a change");
    let scans_before = counting.scans.load(Ordering::SeqCst);

    let aliases = MediaAliasHandle::default();
    let follower = tokio::spawn({
        let store = Arc::clone(&store);
        let aliases = aliases.clone();
        async move {
            crate::media_alias_feed::follow(
                &store,
                &aliases,
                Box::pin(UnboundedReceiverStream::new(rx)),
                ResyncBackoff::default(),
                &crate::health::Stalls::default(),
            )
            .await;
        }
    });
    let url = format!("/media/{TOKEN}");
    assert!(answers_soon(&aliases, "/b.jpg", Some(&url)).await);
    assert_eq!(aliases.len(), 2);
    assert_eq!(
        aliases.lookup("/a.jpg"),
        Some(url.clone()),
        "the change queued behind the gap was folded into the rebuild, not applied after it"
    );
    assert_eq!(
        counting.scans.load(Ordering::SeqCst) - scans_before,
        1,
        "the gap and the change queued behind it cost one rebuild"
    );

    // A change after the rebuild: applied by id, with point reads only.
    let other = seed_media(&store, "018f3c2a-7b19-7c44-9e0d-2a1f6b8e5d91").await;
    seed_aliases(&store, other, &["/c.jpg"]).await;
    let row = alias_row(&counting.inner, "/c.jpg").await;
    tx.send(FeedEvent::Change(Change {
        version: 2,
        kind: ChangeKind::Create,
        type_name: TypeName::from(MEDIA_ALIAS_TYPE),
        object_id: row,
        fields: None,
        origin: None,
    }))
    .expect("queue the change");
    assert!(
        answers_soon(
            &aliases,
            "/c.jpg",
            Some("/media/018f3c2a-7b19-7c44-9e0d-2a1f6b8e5d91")
        )
        .await
    );
    assert_eq!(
        counting.scans.load(Ordering::SeqCst) - scans_before,
        1,
        "a change is applied in place, never by a rescan"
    );

    drop(tx);
    follower.await.expect("the follower ends with its feed");
}

/// A follower that stops while the loop runs would leave the alias table frozen with
/// nothing to say so. Its feed ending must end the regen loop with an error, as a dead loop
/// is surfaced: the cache clock is poisoned, so request renders stop filling the cache.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_regen_loop_fails_when_the_media_alias_feed_ends() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (store, blobs, _theme) = boot(dir.path());
    let engine = ServeEngine::new(Arc::clone(&store), blobs, Arc::new(NoCustomBlocks))
        .with_media_aliases(MediaAliasHandle::default());

    // The loop's own feed stays open (its sender is held); the alias feed ends at once.
    let (_loop_tx, loop_rx) = tokio::sync::mpsc::unbounded_channel::<FeedEvent>();
    let (alias_tx, alias_rx) = tokio::sync::mpsc::unbounded_channel::<FeedEvent>();
    drop(alias_tx);
    let result = tokio::time::timeout(
        Duration::from_secs(10),
        engine.run_regen(RegenFeed {
            stream: Box::pin(UnboundedReceiverStream::new(loop_rx)),
            redirects: None,
            media_aliases: Some(Box::pin(UnboundedReceiverStream::new(alias_rx))),
            site_files: None,
            running: engine.prerender_cache().regen_running(),
        }),
    )
    .await
    .expect("the regen loop must not keep running once the media-alias feed has ended");

    assert!(
        result.is_err(),
        "a stopped media-alias follower is an error"
    );
    assert_eq!(
        engine.prerender_cache().begin_render().tag(),
        None,
        "the loop ended as a dead loop does: the cache clock is poisoned"
    );
}
