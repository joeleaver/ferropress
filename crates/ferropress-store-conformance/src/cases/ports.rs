//! The plugin host's synchronous ports: `content:read`, `content:write` and
//! `plugin_settings`. Synchronous calls block, so callers run these from a
//! blocking context (`spawn_blocking`).

use ferropress_core::entity::plugin_setting_key;
use ferropress_core::plugin_caps::{ContentReader, ContentWriter, PluginSettingsReader};
use ferropress_core::store::RhypeStore;
use ferropress_core::value::{ObjectId, TypeName, Value};
use ferropress_core::{PAGE_TYPE, POST_TYPE, SETTING_TYPE, Status};

use crate::{fields, s};

/// Seed what the sync cases read: a published post, a draft page and a
/// plugin setting. Async (through the data port).
pub async fn seed(store: &dyn RhypeStore) -> ObjectId {
    let published = store
        .create(
            &TypeName::from(POST_TYPE),
            fields([
                ("slug", s("live")),
                ("title", s("Live post")),
                ("status", s(Status::Published.as_str())),
            ]),
        )
        .await
        .expect("post");
    store
        .create(
            &TypeName::from(PAGE_TYPE),
            fields([
                ("slug", s("draft-page")),
                ("status", s(Status::Draft.as_str())),
            ]),
        )
        .await
        .expect("page");
    store
        .create(
            &TypeName::from(SETTING_TYPE),
            fields([
                ("key", s(&plugin_setting_key("demo", "colour"))),
                ("value", s("\"teal\"")),
            ]),
        )
        .await
        .expect("setting");
    published
}

/// `lookup_published_slug` finds published content only.
pub fn content_reader(reader: &dyn ContentReader, published: ObjectId) {
    let hit = reader
        .lookup_published_slug("live")
        .expect("lookup")
        .expect("the published post");
    assert_eq!((hit.id, hit.type_name.as_str()), (published.0, POST_TYPE));
    assert_eq!(hit.title, "Live post");
    assert!(
        reader
            .lookup_published_slug("draft-page")
            .expect("lookup")
            .is_none()
    );
    assert!(
        reader
            .lookup_published_slug("nope")
            .expect("lookup")
            .is_none()
    );
    assert!(reader.lookup_published_slug("").expect("lookup").is_none());
}

/// `get_setting` reads a plugin's own namespaced JSON value.
pub fn plugin_settings(reader: &dyn PluginSettingsReader) {
    assert_eq!(
        reader.get_setting("demo", "colour").expect("get"),
        Some(serde_json::json!("teal"))
    );
    assert_eq!(reader.get_setting("demo", "missing").expect("get"), None);
    assert_eq!(reader.get_setting("other", "colour").expect("get"), None);
}

/// `create_page_stub` is idempotent per slug; `set_meta` nests under the
/// namespace and refuses non-content types. Returns the stub id so the caller
/// can read it back through the async port.
pub fn content_writer(writer: &dyn ContentWriter) -> u64 {
    let id = writer.create_page_stub("stub", "Stub").expect("stub");
    assert_eq!(writer.create_page_stub("stub", "Again").expect("again"), id);
    writer
        .set_meta(PAGE_TYPE, id, "demo", "k", serde_json::json!({"n": 1}))
        .expect("set_meta");
    writer
        .set_meta(PAGE_TYPE, id, "demo", "k2", serde_json::json!(true))
        .expect("set_meta again");
    assert!(
        writer
            .set_meta(SETTING_TYPE, 1, "demo", "k", serde_json::json!(1))
            .is_err()
    );
    id
}

/// Read back what [`content_writer`] wrote.
pub async fn content_writer_effects(store: &dyn RhypeStore, stub: u64) {
    let page = store
        .get(&TypeName::from(PAGE_TYPE), ObjectId(stub))
        .await
        .expect("stub");
    assert_eq!(page.get("status"), Some(&s(Status::Draft.as_str())));
    assert_eq!(page.get("path"), Some(&s("stub")));
    assert_eq!(
        page.get("meta"),
        Some(&Value::Json(
            serde_json::json!({"demo": {"k": {"n": 1}, "k2": true}})
        ))
    );
}
