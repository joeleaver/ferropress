//! Write origins: the plugin `ContentWriter` stamps its writes with
//! [`PLUGIN_ORIGIN`], the feed delivers that origin on each change, and a
//! subscriber excluding it (the action-hook bridge's loop guard) never sees
//! them, while untagged writes still come through.
//!
//! Links and unlinks produce no change events on the port's feed at all,
//! tagged or not (the adapters drop rhypedb's edge events, see
//! `RhypeStore::subscribe`), so there is nothing to tag there.

use std::sync::Arc;

use futures_util::stream::BoxStream;

use ferropress_core::PAGE_TYPE;
use ferropress_core::error::CoreError;
use ferropress_core::plugin_caps::{ContentWriter, PLUGIN_ORIGIN};
use ferropress_core::query::{ChangeKind, FeedEvent, SubscribeFilter};
use ferropress_core::store::RhypeStore;
use ferropress_core::value::{ObjectId, TypeName};

use crate::{fields, next_event, s};

fn pages(exclude_origin: Option<u64>) -> SubscribeFilter {
    SubscribeFilter {
        type_name: Some(TypeName::from(PAGE_TYPE)),
        object_id: None,
        kinds: Vec::new(),
        exclude_origin,
    }
}

/// The next event, which must be a `kind` change of Page `id` carrying `origin`.
async fn expect(
    feed: &mut BoxStream<'static, FeedEvent>,
    kind: ChangeKind,
    id: ObjectId,
    origin: Option<u64>,
) {
    match next_event(feed).await {
        FeedEvent::Change(c) => assert_eq!(
            (c.kind, c.type_name.as_str(), c.object_id, c.origin),
            (kind, PAGE_TYPE, id, origin)
        ),
        other => panic!("expected a {kind:?} of {id:?} with origin {origin:?}, got {other:?}"),
    }
}

/// A plugin's create (`create_page_stub`) and update (`set_meta`) arrive on an
/// unfiltered feed tagged `PLUGIN_ORIGIN`; a feed excluding that origin skips
/// both and delivers the untagged write that follows them as its first event
/// (the feed is ordered, so nothing was merely late).
pub async fn plugin_writes_carry_their_origin<S>(store: Arc<S>)
where
    S: RhypeStore + ContentWriter + 'static,
{
    let mut all = store.subscribe(pages(None)).await.expect("subscribe all");
    let mut guarded = store
        .subscribe(pages(Some(PLUGIN_ORIGIN)))
        .await
        .expect("subscribe guarded");

    let writer = Arc::clone(&store);
    let stub = tokio::task::spawn_blocking(move || {
        let stub = writer.create_page_stub("plugin-made", "Plugin made")?;
        writer.set_meta(
            PAGE_TYPE,
            stub,
            "origin-case",
            "seen",
            serde_json::json!(true),
        )?;
        Ok::<_, CoreError>(ObjectId(stub))
    })
    .await
    .expect("join")
    .expect("plugin writes");
    let by_hand = store
        .create(&TypeName::from(PAGE_TYPE), fields([("slug", s("by-hand"))]))
        .await
        .expect("untagged create");

    expect(&mut all, ChangeKind::Create, stub, Some(PLUGIN_ORIGIN)).await;
    expect(&mut all, ChangeKind::Update, stub, Some(PLUGIN_ORIGIN)).await;
    expect(&mut all, ChangeKind::Create, by_hand, None).await;

    expect(&mut guarded, ChangeKind::Create, by_hand, None).await;
}
