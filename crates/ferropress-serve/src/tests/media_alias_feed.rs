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
    });
    let store: Arc<dyn RhypeStore> = counting.clone();
    let media = seed_media(&store, TOKEN).await;
    seed_aliases(&store, media, &["/a.jpg", "/b.jpg"]).await;

    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    tx.send(FeedEvent::Resync {
        reason: "test gap".to_owned(),
    })
    .expect("queue the gap");
    // Queued behind the gap, so folded into its rebuild.
    tx.send(FeedEvent::Change(Change {
        version: 1,
        kind: ChangeKind::Create,
        type_name: TypeName::from(MEDIA_ALIAS_TYPE),
        object_id: ObjectId(1),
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
            )
            .await;
        }
    });
    let url = format!("/media/{TOKEN}");
    assert!(answers_soon(&aliases, "/b.jpg", Some(&url)).await);
    assert_eq!(aliases.len(), 2);
    assert_eq!(
        counting.scans.load(Ordering::SeqCst) - scans_before,
        1,
        "the gap and the change queued behind it cost one rebuild"
    );

    // A change after the rebuild: applied by id, with point reads only.
    let other = seed_media(&store, "018f3c2a-7b19-7c44-9e0d-2a1f6b8e5d91").await;
    seed_aliases(&store, other, &["/c.jpg"]).await;
    // Looked up on the uncounted inner store: this test's own read, not the follower's.
    let row = counting
        .inner
        .scan(&TypeName::from(MEDIA_ALIAS_TYPE))
        .await
        .expect("read the alias rows")
        .into_iter()
        .find(|r| r.get("path") == Some(&Value::String("/c.jpg".to_owned())))
        .expect("the new row")
        .id;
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
