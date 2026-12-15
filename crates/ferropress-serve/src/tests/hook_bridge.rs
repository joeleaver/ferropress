//! The change-feed -> ACTION hook bridge.

use super::*;

// ---------------------------------------------------------------------------
// Change-feed -> ACTION hook bridge
// ---------------------------------------------------------------------------

use crate::HookBridge;
use crate::hook_bridge::{action_name, change_payload};
use ferropress_core::ContentWriter;

/// A [`HookDispatcher`] double that records every dispatched event and answers
/// [`has_hooks`] from a fixed allow-set — so a test can both prove the gate and
/// inspect exactly what the bridge emitted.
struct RecordingDispatcher {
    allow: HashSet<String>,
    seen: Mutex<Vec<(String, HookKind, serde_json::Value)>>,
}

impl RecordingDispatcher {
    fn new<const N: usize>(allow: [&str; N]) -> Self {
        Self {
            allow: allow.iter().map(|s| s.to_string()).collect(),
            seen: Mutex::new(Vec::new()),
        }
    }
    fn events(&self) -> Vec<(String, HookKind, serde_json::Value)> {
        self.seen.lock().unwrap().clone()
    }
}

impl HookDispatcher for RecordingDispatcher {
    fn dispatch(&self, event: HookEvent) -> ferropress_core::error::Result<HookEvent> {
        self.seen
            .lock()
            .unwrap()
            .push((event.name.clone(), event.kind, event.payload.clone()));
        Ok(event)
    }
    fn has_hooks(&self, name: &str) -> bool {
        self.allow.contains(name)
    }
}

/// A synthetic change of an arbitrary type (the `change` helper above is Post-only).
pub(super) fn change_of(kind: ChangeKind, type_name: &str, id: u64, version: u64) -> Change {
    Change {
        version,
        kind,
        type_name: TypeName::from(type_name),
        object_id: ObjectId(id),
        fields: None,
        origin: None,
    }
}

#[test]
fn action_name_maps_type_and_kind() {
    assert_eq!(
        action_name(&change_of(ChangeKind::Create, POST_TYPE, 1, 1)),
        "post.created"
    );
    assert_eq!(
        action_name(&change_of(ChangeKind::Update, PAGE_TYPE, 1, 1)),
        "page.updated"
    );
    assert_eq!(
        action_name(&change_of(ChangeKind::Delete, COMMENT_TYPE, 1, 1)),
        "comment.deleted"
    );
}

#[test]
fn change_payload_carries_identity() {
    let payload = change_payload(&change_of(ChangeKind::Update, COMMENT_TYPE, 42, 7));
    assert_eq!(payload["version"], 7);
    assert_eq!(payload["type"], "Comment");
    assert_eq!(payload["kind"], "update");
    assert_eq!(payload["object_id"], 42);
    // The embedded feed carries no fields, so the key is omitted (not null).
    assert!(payload.get("fields").is_none(), "no fields key: {payload}");
}

#[test]
fn change_payload_forwards_present_fields() {
    // The change's scalar `fields` (the engine's JSON projection) reach the plugin
    // as ordinary JSON, forwarded verbatim into the action payload.
    let change = Change {
        version: 3,
        kind: ChangeKind::Update,
        type_name: TypeName::from(POST_TYPE),
        object_id: ObjectId(9),
        fields: Some(serde_json::json!({ "title": "hi", "n": 42 })),
        origin: None,
    };

    let payload = change_payload(&change);
    assert_eq!(payload["fields"]["title"], "hi", "{payload}");
    assert_eq!(payload["fields"]["n"], 42, "{payload}");
}

#[tokio::test]
async fn dispatch_change_is_gated_by_has_hooks() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, _blobs, _theme) = boot(tmp.path());
    // Only `post.created` is registered.
    let rec = Arc::new(RecordingDispatcher::new(["post.created"]));
    let bridge = HookBridge::new(store, rec.clone());

    // Registered action -> dispatched.
    bridge
        .dispatch_change(&change_of(ChangeKind::Create, POST_TYPE, 5, 1))
        .await;
    // Unregistered action (no `post.updated` hook) -> skipped (no payload built).
    bridge
        .dispatch_change(&change_of(ChangeKind::Update, POST_TYPE, 5, 2))
        .await;

    let events = rec.events();
    assert_eq!(events.len(), 1, "only the registered action dispatches");
    let (name, kind, payload) = &events[0];
    assert_eq!(name, "post.created");
    assert_eq!(*kind, HookKind::Action);
    assert_eq!(payload["object_id"], 5);
    assert_eq!(payload["type"], "Post");
    assert_eq!(payload["kind"], "create");
}

#[tokio::test]
async fn form_types_and_stored_secrets_never_reach_action_hooks() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, _blobs, _theme) = boot(tmp.path());
    // A plugin registering every form action still gets none of them: submissions carry
    // visitors' personal data, and actions need no capability (docs/design/forms.md, 4.3).
    let types: Vec<&str> = ferropress_core::forms::FORM_TYPES
        .into_iter()
        .chain([ferropress_core::stored_secrets::STORED_SECRET_TYPE])
        .collect();
    let names: Vec<String> = types
        .iter()
        .flat_map(|t| {
            let t = t.to_ascii_lowercase();
            ["created", "updated", "deleted"].map(|v| format!("{t}.{v}"))
        })
        .collect();
    let rec = Arc::new(RecordingDispatcher {
        allow: names.iter().cloned().collect(),
        seen: Mutex::new(Vec::new()),
    });
    let bridge = HookBridge::new(store, rec.clone());
    for (i, type_name) in types.iter().enumerate() {
        for kind in [ChangeKind::Create, ChangeKind::Update, ChangeKind::Delete] {
            bridge
                .dispatch_change(&change_of(kind, type_name, i as u64 + 1, 1))
                .await;
        }
    }
    assert!(rec.events().is_empty(), "{:?}", rec.events());
    assert_eq!(
        names.len(),
        18,
        "every form type and stored secrets, every verb"
    );
}

/// Re-run `probe` until it yields `Some` (the bridge dispatches asynchronously),
/// panicking with `what` after 5s.
async fn wait_for<T>(what: &str, mut probe: impl AsyncFnMut() -> Option<T>) -> T {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        if let Some(found) = probe().await {
            return found;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "timed out waiting for {what}"
        );
        tokio::time::sleep(std::time::Duration::from_millis(2)).await;
    }
}

/// The LIVE bridge: a real `subscribe` -> action dispatch, exactly as
/// `ferropress-server` spawns it. Proves the subscription wiring + gating end to
/// end against a real embedded store change feed.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn live_bridge_dispatches_action_on_change() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (store, _blobs, _theme) = boot(tmp.path());
    let id = seed_post(&store, SLUG, Status::Published).await;

    let rec = Arc::new(RecordingDispatcher::new(["post.created", "post.updated"]));
    let bridge = Arc::new(HookBridge::new(Arc::clone(&store), rec.clone()));
    // Subscribed before the update below, so its change is on the bridge's feed.
    let feed = bridge.start().await.expect("subscribe the bridge");
    let run = Arc::clone(&bridge);
    let handle = tokio::spawn(async move {
        let _ = run.run_feed(feed).await;
    });

    let mut patch: HashMap<String, Value> = HashMap::new();
    patch.insert("title".to_owned(), Value::String("edited".to_owned()));
    store
        .update(&TypeName::from(POST_TYPE), id, patch)
        .await
        .expect("update");
    let got = wait_for("a post.updated action", async || {
        rec.events()
            .into_iter()
            .find(|(name, _, _)| name == "post.updated")
    })
    .await;
    handle.abort();

    let (name, kind, payload) = got;
    assert_eq!(name, "post.updated");
    assert_eq!(kind, HookKind::Action);
    assert_eq!(
        payload["object_id"].as_u64(),
        Some(id.0),
        "action payload identifies the changed object: {payload}"
    );
    assert_eq!(payload["type"], "Post");
    assert_eq!(payload["kind"], "update");
}

/// A [`HookDispatcher`] that, on each `post.created`/`post.updated` action, does a
/// real `content:write`-style write (`set_meta`) via the injected [`ContentWriter`]
/// — exactly what the backlink-index plugin does — and counts every dispatch. Used
/// to prove the feed-loop guard.
struct WriteOnActionDispatcher {
    writer: Arc<dyn ContentWriter>,
    post_id: u64,
    /// The `object_id` of every dispatched action, in order.
    dispatched: Mutex<Vec<u64>>,
}

impl WriteOnActionDispatcher {
    fn dispatched(&self) -> Vec<u64> {
        self.dispatched.lock().unwrap().clone()
    }
}

impl HookDispatcher for WriteOnActionDispatcher {
    fn dispatch(&self, event: HookEvent) -> ferropress_core::error::Result<HookEvent> {
        let seq = {
            let mut seen = self.dispatched.lock().unwrap();
            seen.push(event.payload["object_id"].as_u64().unwrap_or_default());
            seen.len()
        };
        // A plugin-style write on the SAME post. The ContentWriter impl stamps it
        // with PLUGIN_ORIGIN, which the bridge's subscription excludes — so this
        // write must NOT come back around as another action dispatch.
        let _ = self.writer.set_meta(
            POST_TYPE,
            self.post_id,
            "loop-test",
            "touched",
            serde_json::json!(seq),
        );
        Ok(event)
    }
    fn has_hooks(&self, name: &str) -> bool {
        name == "post.created" || name == "post.updated"
    }
}

/// THE feed-loop correctness proof (what rhypedb#13 unblocked): a write from an
/// ACTION does not re-dispatch the action. A real `HookBridge` runs over a real store
/// with a write-capable action: an external post update dispatches the action, which
/// writes back to the same post via `content:write`. That write is stamped
/// PLUGIN_ORIGIN, and the bridge drops it twice over (its subscription excludes that
/// origin, and `dispatch_change` refuses it), so it must never come back as another
/// dispatch. The test fails only if both guards are gone; each guard alone holds.
///
/// No waiting for things to go quiet: the feed is ordered. After the action's write
/// has landed, an external update to a SECOND post is the barrier. Once the bridge
/// has dispatched that one, anything the plugin write could have caused was already
/// dispatched, so the first post must have exactly one dispatch.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn write_capable_action_does_not_feed_loop() {
    let concrete = Arc::new(EmbeddedStore::open_in_memory().expect("open in-memory store"));
    let store: Arc<dyn RhypeStore> = concrete.clone();
    let writer: Arc<dyn ContentWriter> = concrete.clone();

    let id = seed_post(&store, SLUG, Status::Published).await;
    let barrier = seed_post(&store, "barrier", Status::Published).await;

    let disp = Arc::new(WriteOnActionDispatcher {
        writer,
        post_id: id.0,
        dispatched: Mutex::new(Vec::new()),
    });
    let bridge = Arc::new(HookBridge::new(Arc::clone(&store), disp.clone()));
    let feed = bridge.start().await.expect("subscribe the bridge");
    let run = Arc::clone(&bridge);
    let handle = tokio::spawn(async move {
        let _ = run.run_feed(feed).await;
    });

    let touch = async |post: ObjectId| {
        let mut patch: HashMap<String, Value> = HashMap::new();
        patch.insert("title".to_owned(), Value::String("external".to_owned()));
        store
            .update(&TypeName::from(POST_TYPE), post, patch)
            .await
            .expect("external update");
    };

    // One external update: the action runs once and writes to the post.
    touch(id).await;
    let meta = wait_for(
        "the action's content:write to land on the post",
        async || {
            let obj = RhypeStore::get(store.as_ref(), &TypeName::from(POST_TYPE), id)
                .await
                .expect("get post");
            match obj.get("meta") {
                Some(Value::Json(serde_json::Value::Object(m))) if m.contains_key("loop-test") => {
                    Some(m.clone())
                }
                _ => None,
            }
        },
    )
    .await;
    // The guard was really exercised: the plugin write happened, so a broken
    // filter would have an event to re-dispatch.
    assert!(meta.contains_key("loop-test"));

    // The barrier: dispatched only after everything committed before it.
    touch(barrier).await;
    wait_for("the barrier post's action", async || {
        disp.dispatched().contains(&barrier.0).then_some(())
    })
    .await;
    handle.abort();

    let dispatched = disp.dispatched();
    let for_post = dispatched.iter().filter(|&&d| d == id.0).count();
    assert_eq!(
        for_post, 1,
        "feed loop detected: the post's one external update dispatched {for_post} actions ({dispatched:?})"
    );
}
