//! The plugin host's synchronous capability ports over the blocking connection:
//! `ContentReader` (`content:read`), `ContentWriter` (`content:write`) and
//! `PluginSettingsReader` (`plugin_settings`). Behaviour mirrors the embedded
//! adapter's implementations field for field.
//!
//! ORIGIN GAP: the embedded `ContentWriter` stamps every write with
//! [`PLUGIN_ORIGIN`](ferropress_core::plugin_caps::PLUGIN_ORIGIN) so the
//! action-hook bridge (subscribed with `exclude_origin = PLUGIN_ORIGIN`) never
//! re-dispatches a plugin's own write. rhypedb's wire protocol carries no write
//! origin at the pinned rev (rhypedb#62 adds it), so these writes are UNTAGGED
//! and would loop back through the bridge. The server therefore refuses to load
//! any plugin granted `content:write` in remote mode; this implementation exists
//! so the port is complete and is exercised by the conformance suite.

use std::sync::Mutex;

use ferropress_core::block::BlockTree;
use ferropress_core::entity::plugin_setting_key;
use ferropress_core::error::{CoreError, Result};
use ferropress_core::plugin_caps::{
    ContentReader, ContentWriter, PluginSettingsReader, PublishedRef,
};
use ferropress_core::query::{Compare, FilterSpec};
use ferropress_core::value::{FieldMap, Object, TypeName, Value, now_millis};
use ferropress_core::{PAGE_TYPE, POST_TYPE, SETTING_TYPE, Status};
use rhypedb_client::QueryResult;

use crate::RemoteStore;
use crate::conn::{Idempotency, shape_error};
use crate::convert::from_wire_object;
use crate::query;

/// Serializes `set_meta`'s read-modify-write within this process, as the
/// embedded adapter's `meta_write_lock` does.
static META_WRITE_LOCK: Mutex<()> = Mutex::new(());

impl RemoteStore {
    /// The first object of `type_name` whose String `field` equals `value`.
    fn find_one(&self, type_name: &str, field: &str, value: &str) -> Result<Option<Object>> {
        let q = query::filter(&FilterSpec {
            type_name: TypeName::from(type_name),
            field: field.to_owned(),
            op: Compare::Eq,
            value: Value::String(value.to_owned()),
            limit: Some(1),
        })?;
        match self.sync_conn().query(&q, Idempotency::Read)? {
            QueryResult::Objects(v) => Ok(v.into_iter().next().map(from_wire_object)),
            other => Err(shape_error("filter", &other)),
        }
    }
}

impl ContentReader for RemoteStore {
    fn lookup_published_slug(&self, slug: &str) -> Result<Option<PublishedRef>> {
        if slug.is_empty() {
            return Ok(None);
        }
        // Post first, then Page — the public read path's permalink order.
        for type_name in [POST_TYPE, PAGE_TYPE] {
            if let Some(obj) = self.find_one(type_name, "slug", slug)? {
                let published = matches!(
                    obj.get("status"),
                    Some(Value::String(s)) if s == Status::Published.as_str()
                );
                if published {
                    let title = match obj.get("title") {
                        Some(Value::String(s)) => s.clone(),
                        _ => String::new(),
                    };
                    return Ok(Some(PublishedRef {
                        id: obj.id.0,
                        type_name: type_name.to_owned(),
                        title,
                        slug: slug.to_owned(),
                    }));
                }
            }
        }
        Ok(None)
    }
}

impl ContentWriter for RemoteStore {
    fn create_page_stub(&self, slug: &str, title: &str) -> Result<u64> {
        if slug.is_empty() {
            return Err(CoreError::Store(
                "create_page_stub: slug must not be empty".to_owned(),
            ));
        }
        if let Some(existing) = self.find_one(PAGE_TYPE, "slug", slug)? {
            return Ok(existing.id.0);
        }
        // A draft with an empty body at a top-level path (= slug), exactly as
        // the embedded writer creates it.
        let empty_body = BlockTree::from_blocks(Vec::new()).to_json_value()?;
        let mut fields = FieldMap::new();
        fields.insert("slug".to_owned(), Value::String(slug.to_owned()));
        fields.insert("path".to_owned(), Value::String(slug.to_owned()));
        fields.insert("title".to_owned(), Value::String(title.to_owned()));
        fields.insert(
            "status".to_owned(),
            Value::String(Status::Draft.as_str().to_owned()),
        );
        fields.insert("block_tree".to_owned(), Value::Json(empty_body));
        fields.insert("created_at".to_owned(), Value::DateTime(now_millis()));
        let q = query::create(PAGE_TYPE, &fields)?;
        match self.sync_conn().query(&q, Idempotency::Write)? {
            QueryResult::Single(o) => Ok(o.id),
            other => Err(shape_error("create_page_stub", &other)),
        }
    }

    fn set_meta(
        &self,
        type_name: &str,
        id: u64,
        namespace: &str,
        key: &str,
        value: serde_json::Value,
    ) -> Result<()> {
        if type_name != POST_TYPE && type_name != PAGE_TYPE {
            return Err(CoreError::Store(format!(
                "set_meta: type `{type_name}` is not writable (only {POST_TYPE}/{PAGE_TYPE})"
            )));
        }
        if namespace.is_empty() || key.is_empty() {
            return Err(CoreError::Store(
                "set_meta: namespace and key must not be empty".to_owned(),
            ));
        }
        let _guard = META_WRITE_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());

        let obj = match self
            .sync_conn()
            .query(&query::get(type_name, id)?, Idempotency::Read)?
        {
            QueryResult::Single(o) => from_wire_object(o),
            other => return Err(shape_error("set_meta", &other)),
        };
        let mut meta = match obj.get("meta") {
            Some(Value::Json(serde_json::Value::Object(m))) => m.clone(),
            _ => serde_json::Map::new(),
        };
        let mut ns = match meta.get(namespace) {
            Some(serde_json::Value::Object(m)) => m.clone(),
            _ => serde_json::Map::new(),
        };
        ns.insert(key.to_owned(), value);
        meta.insert(namespace.to_owned(), serde_json::Value::Object(ns));

        let mut patch = FieldMap::new();
        patch.insert(
            "meta".to_owned(),
            Value::Json(serde_json::Value::Object(meta)),
        );
        match self
            .sync_conn()
            .query(&query::update(type_name, id, &patch)?, Idempotency::Write)?
        {
            QueryResult::Single(_) => Ok(()),
            other => Err(shape_error("set_meta", &other)),
        }
    }
}

impl PluginSettingsReader for RemoteStore {
    fn get_setting(&self, namespace: &str, key: &str) -> Result<Option<serde_json::Value>> {
        if namespace.is_empty() || key.is_empty() {
            return Ok(None);
        }
        let full = plugin_setting_key(namespace, key);
        let hit = self.find_one(SETTING_TYPE, "key", &full)?;
        // `Setting.value` holds JSON text; an unparseable value reads as unset.
        match hit.as_ref().and_then(|obj| obj.get("value")) {
            Some(Value::String(raw)) => Ok(serde_json::from_str(raw).ok()),
            _ => Ok(None),
        }
    }
}
