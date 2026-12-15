//! The live site-file table: each site file's path → where its bytes are and how they are
//! served ([`ferropress_core::site_files`]).
//!
//! The HTTP page fallback asks this table first, so a request for a site file is answered
//! with one `HashMap` lookup and one blob read, and every other request pays one lookup
//! that misses. It holds no bytes, only each file's blob key, type, size and digest.
//!
//! The table is kept by reloading it whole on each `SiteFile` change, off a feed of its own
//! beside the regen loop ([`crate::reload_feed`]), the redirect table's discipline: a site
//! has at most [`MAX_FILES`](ferropress_core::site_files::MAX_FILES) of them, so a scan is
//! cheap, and a file uploaded on any instance is served on every one one scan later.

use std::collections::HashMap;
use std::sync::Arc;

use ferropress_core::SITE_FILE_TYPE;
use ferropress_core::error::Result;
use ferropress_core::query::{Compare, FeedEvent, FilterSpec};
use ferropress_core::site_files::kind_of;
use ferropress_core::store::RhypeStore;
use ferropress_core::value::{Object, ObjectId, TypeName, Value};
use futures_core::stream::BoxStream;
use parking_lot::RwLock;

use crate::feed_follower::Following;
use crate::health::Stalls;
use crate::reload_feed;
use crate::resync::ResyncBackoff;

/// One site file, as the HTTP path serves it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SiteFileEntry {
    pub id: ObjectId,
    /// Where its bytes are in the blob store.
    pub blob_key: String,
    /// The `Content-Type` it is served with (from its path's extension).
    pub content_type: &'static str,
    pub byte_size: u64,
    /// The hex SHA-256 of its bytes: its strong `ETag`.
    pub sha256: String,
}

impl SiteFileEntry {
    /// The quoted `ETag` the file is served with.
    pub fn etag(&self) -> String {
        format!("\"{}\"", self.sha256)
    }
}

/// Site-file path (as stored, which is also its request form) → the file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SiteFileMap {
    by_path: HashMap<String, SiteFileEntry>,
}

impl SiteFileMap {
    /// The site file at `path` (a decoded request path), if any. Matched exactly: case
    /// matters, and `/tool.html/` is not `/tool.html`.
    pub fn lookup(&self, path: &str) -> Option<&SiteFileEntry> {
        self.by_path.get(path)
    }

    /// Number of files.
    pub fn len(&self) -> usize {
        self.by_path.len()
    }

    /// Whether there are none.
    pub fn is_empty(&self) -> bool {
        self.by_path.is_empty()
    }

    /// The entry a stored row serves, or `None` for a row that can't be served (no path,
    /// blob key or digest, or a path whose type isn't allowed: never written by Ferropress).
    fn entry_of(row: &Object) -> Option<(String, SiteFileEntry)> {
        let text = |key: &str| match row.get(key) {
            Some(Value::String(s)) if !s.is_empty() => Some(s.clone()),
            _ => None,
        };
        let path = text("path")?;
        let kind = kind_of(&path)?;
        let byte_size = match row.get("byte_size") {
            Some(Value::U64(n)) => *n,
            _ => 0,
        };
        Some((
            path,
            SiteFileEntry {
                id: row.id,
                blob_key: text("blob_key")?,
                content_type: kind.content_type,
                byte_size,
                sha256: text("sha256")?,
            },
        ))
    }
}

/// Read every site file from the store (one `SiteFile` scan).
pub async fn load_site_files(store: &Arc<dyn RhypeStore>) -> Result<SiteFileMap> {
    let mut map = SiteFileMap::default();
    for row in store.scan(&TypeName::from(SITE_FILE_TYPE)).await? {
        if let Some((path, entry)) = SiteFileMap::entry_of(&row) {
            map.by_path.insert(path, entry);
        }
    }
    Ok(map)
}

/// Read the site file at `path` straight from the store, past the live table: the HTTP path
/// asks when the table names bytes that are gone, which happens only while the table trails
/// a replace (the replace deletes the old bytes once the row points at the new ones).
pub async fn load_site_file_at(
    store: &Arc<dyn RhypeStore>,
    path: &str,
) -> Result<Option<SiteFileEntry>> {
    let rows = store
        .filter(FilterSpec {
            type_name: TypeName::from(SITE_FILE_TYPE),
            field: "path".to_owned(),
            op: Compare::Eq,
            value: Value::String(path.to_owned()),
            limit: Some(1),
        })
        .await?;
    Ok(rows
        .first()
        .and_then(SiteFileMap::entry_of)
        .map(|(_, entry)| entry))
}

/// A cheaply cloneable handle to the current [`SiteFileMap`], shared by the HTTP read path
/// and the engine's follower that reloads it. Reads clone the inner `Arc` under a short read
/// lock; a reload swaps it under a short write lock.
#[derive(Clone, Default)]
pub struct SiteFileHandle(Arc<RwLock<Arc<SiteFileMap>>>);

impl SiteFileHandle {
    /// Seed the handle with a table.
    pub fn new(initial: SiteFileMap) -> Self {
        Self(Arc::new(RwLock::new(Arc::new(initial))))
    }

    /// The current table (cheap `Arc` clone).
    pub fn current(&self) -> Arc<SiteFileMap> {
        Arc::clone(&self.0.read())
    }

    /// Replace the table (a full reload).
    pub fn set(&self, next: SiteFileMap) {
        *self.0.write() = Arc::new(next);
    }

    /// The site file at `path` (a decoded request path), if any.
    pub fn lookup(&self, path: &str) -> Option<SiteFileEntry> {
        self.current().lookup(path).cloned()
    }
}

/// Subscribe to `SiteFile` changes. Open it BEFORE the boot load of the table.
pub(crate) async fn subscribe(
    store: &Arc<dyn RhypeStore>,
) -> Result<BoxStream<'static, FeedEvent>> {
    reload_feed::subscribe(store, SITE_FILE_TYPE).await
}

/// The follower keeping `handle` current from `stream`, on a task of its own.
pub(crate) fn spawn(
    store: Arc<dyn RhypeStore>,
    handle: SiteFileHandle,
    stream: BoxStream<'static, FeedEvent>,
    backoff: ResyncBackoff,
    stalls: Stalls,
) -> Following {
    Following::spawn("the site-file table", async move {
        reload_feed::follow(
            "the site-file table",
            stream,
            backoff,
            &stalls,
            || load_site_files(&store),
            |table| handle.set(table),
        )
        .await;
    })
}
