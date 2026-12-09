//! The live media-alias table: old upload paths → the media item now serving those bytes.
//!
//! What an alias is, the form its path is written in, and where it sits in the serving
//! order (after explicit routes, archives, redirect rows and content) are in
//! [`ferropress_core::media_aliases`]. This module keeps an in-memory map from each alias
//! path to its media item's current URL, so a request is answered with one `HashMap`
//! lookup and no store round-trip.
//!
//! ## Kept current incrementally
//!
//! A migrated site can carry thousands of aliases, written a few at a time as an importer
//! uploads each item. Reloading the whole table on every alias change (the redirect table's
//! discipline, fine for its handful of rows) would read the table once per alias written:
//! quadratic in an import. So each change is applied to the map instead, by a follower on a
//! feed of its own beside the regen loop ([`crate::media_alias_feed`]), so an alias never
//! waits for the loop's queued cache work:
//!
//! * a `MediaAlias` create or update re-reads that one row, its `media` link and the item's
//!   `uuid` (three point reads), and maps the row's path to it, dropping whatever path the
//!   row held before;
//! * a `MediaAlias` delete drops the row's path;
//! * a `Media` delete drops every path of that item (its aliases go with it by the
//!   relation's cascade; this keeps the map right whichever event arrives first).
//!
//! The map is keyed by alias row id as well as by path, so a change is applied by id and a
//! stale event can't remove a path another row has since taken. A feed gap rebuilds it from
//! the store ([`load_media_aliases`]: one scan of the alias rows, one batched link read and
//! one batched read of the items).

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use ferropress_core::error::{CoreError, Result};
use ferropress_core::query::{Change, ChangeKind, Edge};
use ferropress_core::redirects::{lookup_key, normalize_path};
use ferropress_core::store::RhypeStore;
use ferropress_core::value::{Object, ObjectId, TypeName, Value};
use ferropress_core::{MEDIA_ALIAS_TYPE, MEDIA_TYPE, is_media_token, media_url};
use parking_lot::RwLock;

/// The `MediaAlias` relation to its media item.
const MEDIA_FIELD: &str = "media";

/// One alias: which row records it, and the item it names.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Entry {
    alias: ObjectId,
    media: ObjectId,
    /// The item's `uuid`, its URL token.
    token: String,
}

/// Alias path (escaped form) → the media item it names.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MediaAliasMap {
    by_path: HashMap<String, Entry>,
    /// Alias row id → the path it is mapped under, so a change is applied by id.
    path_of: HashMap<ObjectId, String>,
}

impl MediaAliasMap {
    /// The current URL of the media item `request_path` is an old path of
    /// (`/media/<token>`), or `None`. `request_path` is as the browser sent it
    /// (percent-encoded), keyed exactly as the redirect table keys a request.
    pub fn lookup(&self, request_path: &str) -> Option<String> {
        let key = lookup_key(request_path)?;
        self.by_path.get(&key).map(|e| media_url(&e.token))
    }

    /// Number of aliases mapped.
    pub fn len(&self) -> usize {
        self.by_path.len()
    }

    /// Whether no alias is mapped.
    pub fn is_empty(&self) -> bool {
        self.by_path.is_empty()
    }

    /// Map `path` to `media`, recorded by row `alias`, replacing whatever path that row
    /// held. A token that isn't a well-formed media token (never written by Ferropress)
    /// maps nothing: the URL built from it would not be one.
    fn put(&mut self, alias: ObjectId, path: &str, media: ObjectId, token: String) {
        self.remove_alias(alias);
        if !is_media_token(&token) {
            return;
        }
        let path = normalize_path(path);
        if let Some(previous) = self.by_path.insert(
            path.clone(),
            Entry {
                alias,
                media,
                token,
            },
        ) {
            // Two rows for one path can't be stored (`path` is unique); if a stale event
            // briefly says otherwise, the newer row owns the path.
            self.path_of.remove(&previous.alias);
        }
        self.path_of.insert(alias, path);
    }

    /// Drop the path alias row `alias` is mapped under, if any.
    fn remove_alias(&mut self, alias: ObjectId) {
        if let Some(path) = self.path_of.remove(&alias)
            && self.by_path.get(&path).is_some_and(|e| e.alias == alias)
        {
            self.by_path.remove(&path);
        }
    }

    /// Drop every path of media item `media`.
    fn remove_media(&mut self, media: ObjectId) {
        let gone: Vec<ObjectId> = self
            .by_path
            .values()
            .filter(|e| e.media == media)
            .map(|e| e.alias)
            .collect();
        for alias in gone {
            self.remove_alias(alias);
        }
    }

    /// Build a map from `(alias id, path, media id, token)` rows — for tests.
    pub fn from_rows(rows: impl IntoIterator<Item = (u64, String, u64, String)>) -> Self {
        let mut map = MediaAliasMap::default();
        for (alias, path, media, token) in rows {
            map.put(ObjectId(alias), &path, ObjectId(media), token);
        }
        map
    }
}

/// Read every alias from the store: one scan of the alias rows, one batched read of their
/// `media` links, one batched read of those items. An alias whose item is gone (or has no
/// usable `uuid`) is skipped.
pub async fn load_media_aliases(store: &Arc<dyn RhypeStore>) -> Result<MediaAliasMap> {
    let alias_type = TypeName::from(MEDIA_ALIAS_TYPE);
    let rows = store.scan(&alias_type).await?;
    let ids: Vec<ObjectId> = rows.iter().map(|r| r.id).collect();
    let links = store.get_links_many(&alias_type, &ids, MEDIA_FIELD).await?;
    let media_ids: Vec<ObjectId> = links
        .iter()
        .filter_map(|l| l.first().copied())
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();
    let tokens: HashMap<ObjectId, String> = store
        .get_many(&TypeName::from(MEDIA_TYPE), &media_ids)
        .await?
        .iter()
        .filter_map(|m| Some((m.id, uuid_of(m)?)))
        .collect();
    let mut map = MediaAliasMap::default();
    for (row, link) in rows.iter().zip(links) {
        let (Some(path), Some(media)) = (path_of(row), link.first().copied()) else {
            continue;
        };
        if let Some(token) = tokens.get(&media) {
            map.put(row.id, &path, media, token.clone());
        }
    }
    Ok(map)
}

/// A shared handle on the live [`MediaAliasMap`]: the HTTP read path looks requests up in
/// it, and its feed follower ([`crate::media_alias_feed`]) keeps it current. Cloning shares
/// the same map.
#[derive(Clone, Default)]
pub struct MediaAliasHandle(Arc<RwLock<MediaAliasMap>>);

impl MediaAliasHandle {
    /// Seed the handle with an initial map (built at startup from the store).
    pub fn new(initial: MediaAliasMap) -> Self {
        Self(Arc::new(RwLock::new(initial)))
    }

    /// Replace the whole map (startup, and the rebuild after a feed gap).
    pub fn set(&self, next: MediaAliasMap) {
        *self.0.write() = next;
    }

    /// The media URL `request_path` is an old path of, if any (the read path's entry point).
    pub fn lookup(&self, request_path: &str) -> Option<String> {
        self.0.read().lookup(request_path)
    }

    /// Number of aliases mapped (tests and tracing).
    pub fn len(&self) -> usize {
        self.0.read().len()
    }

    /// Whether no alias is mapped.
    pub fn is_empty(&self) -> bool {
        self.0.read().is_empty()
    }

    /// Apply one change from the feed (see the module docs). Returns whether the change
    /// was one this table follows. Store reads happen before the map is locked, so a
    /// lookup never waits on the store. An error means the change could not be applied;
    /// the follower then rebuilds the table from the store.
    pub async fn apply_change(&self, store: &Arc<dyn RhypeStore>, change: &Change) -> Result<bool> {
        let ty = change.type_name.as_str();
        if ty == MEDIA_TYPE {
            if change.kind == ChangeKind::Delete {
                self.0.write().remove_media(change.object_id);
            }
            return Ok(true);
        }
        if ty != MEDIA_ALIAS_TYPE {
            return Ok(false);
        }
        let alias = change.object_id;
        if change.kind == ChangeKind::Delete {
            self.0.write().remove_alias(alias);
            return Ok(true);
        }
        match resolve(store, alias).await? {
            Some((path, media, token)) => self.0.write().put(alias, &path, media, token),
            // Deleted since (its delete event follows), or not linked to a live item.
            None => self.0.write().remove_alias(alias),
        }
        Ok(true)
    }
}

/// Read alias row `alias` as it is now: its path, its item and the item's token. `None`
/// when the row, its link or its item is gone.
async fn resolve(
    store: &Arc<dyn RhypeStore>,
    alias: ObjectId,
) -> Result<Option<(String, ObjectId, String)>> {
    let alias_type = TypeName::from(MEDIA_ALIAS_TYPE);
    let row = match store.get(&alias_type, alias).await {
        Ok(row) => row,
        Err(CoreError::NotFound { .. }) => return Ok(None),
        Err(e) => return Err(e),
    };
    let Some(path) = path_of(&row) else {
        return Ok(None);
    };
    let edge = Edge {
        type_name: alias_type,
        id: alias,
        field: MEDIA_FIELD.to_owned(),
    };
    let Some(media) = store.get_links(&edge).await?.first().map(|(id, _)| *id) else {
        return Ok(None);
    };
    let item = match store.get(&TypeName::from(MEDIA_TYPE), media).await {
        Ok(item) => item,
        Err(CoreError::NotFound { .. }) => return Ok(None),
        Err(e) => return Err(e),
    };
    Ok(uuid_of(&item).map(|token| (path, media, token)))
}

fn path_of(row: &Object) -> Option<String> {
    match row.get("path") {
        Some(Value::String(p)) => Some(p.clone()),
        _ => None,
    }
}

fn uuid_of(item: &Object) -> Option<String> {
    match item.get("uuid") {
        Some(Value::String(u)) if is_media_token(u) => Some(u.clone()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOKEN_A: &str = "018f3c2a-7b19-7c44-9e0d-2a1f6b8e5d90";
    const TOKEN_B: &str = "018f3c2a-7b19-7c44-9e0d-2a1f6b8e5d91";

    fn row(alias: u64, path: &str, media: u64, token: &str) -> (u64, String, u64, String) {
        (alias, path.to_owned(), media, token.to_owned())
    }

    #[test]
    fn a_request_for_an_old_path_finds_the_media_url() {
        let map = MediaAliasMap::from_rows([
            row(1, "/wp-content/uploads/2016/06/photo.jpg", 10, TOKEN_A),
            row(
                2,
                "/wp-content/uploads/2016/06/photo-300x200.jpg",
                10,
                TOKEN_A,
            ),
            row(3, "/café.jpg", 11, TOKEN_B),
        ]);
        let url_a = format!("/media/{TOKEN_A}");
        assert_eq!(
            map.lookup("/wp-content/uploads/2016/06/photo.jpg"),
            Some(url_a.clone())
        );
        assert_eq!(
            map.lookup("/wp-content/uploads/2016/06/photo-300x200.jpg/"),
            Some(url_a)
        );
        assert_eq!(
            map.lookup("/caf%C3%A9.jpg"),
            Some(format!("/media/{TOKEN_B}"))
        );
        assert_eq!(map.lookup("/wp-content/uploads/2016/06/other.jpg"), None);
        assert_eq!(map.lookup("/%FF"), None);
    }

    #[test]
    fn a_row_moving_to_a_new_path_drops_its_old_one() {
        let mut map = MediaAliasMap::from_rows([row(1, "/old.jpg", 10, TOKEN_A)]);
        map.put(ObjectId(1), "/new.jpg", ObjectId(10), TOKEN_A.to_owned());
        assert_eq!(map.lookup("/old.jpg"), None);
        assert!(map.lookup("/new.jpg").is_some());
        assert_eq!(map.len(), 1);
    }

    #[test]
    fn removing_a_stale_row_never_drops_a_path_another_row_took() {
        let mut map = MediaAliasMap::from_rows([row(1, "/a.jpg", 10, TOKEN_A)]);
        // Row 2 now holds the path (row 1's delete event not yet applied).
        map.put(ObjectId(2), "/a.jpg", ObjectId(11), TOKEN_B.to_owned());
        map.remove_alias(ObjectId(1));
        assert_eq!(map.lookup("/a.jpg"), Some(format!("/media/{TOKEN_B}")));
    }

    #[test]
    fn deleting_an_item_drops_all_its_paths() {
        let mut map = MediaAliasMap::from_rows([
            row(1, "/a.jpg", 10, TOKEN_A),
            row(2, "/a-150x150.jpg", 10, TOKEN_A),
            row(3, "/b.jpg", 11, TOKEN_B),
        ]);
        map.remove_media(ObjectId(10));
        assert_eq!(map.len(), 1);
        assert!(map.lookup("/b.jpg").is_some());
    }

    #[test]
    fn a_malformed_token_maps_nothing() {
        let map = MediaAliasMap::from_rows([row(1, "/a.jpg", 10, "\"><script>")]);
        assert!(map.is_empty());
    }
}
