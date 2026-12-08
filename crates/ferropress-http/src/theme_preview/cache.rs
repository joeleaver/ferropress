//! The loaded preview trees, shared by the preview requests that show the same thing.
//!
//! A preview page and each of its assets are separate requests, and a draft token renders
//! the draft as it is at each one, so every request reads the target's tree and needs it
//! loaded. Loading compiles and smoke-renders the templates, so the loaded tree is kept,
//! keyed by everything it was built from: the theme, the tree's hash (a draft write or
//! another revision is another hash, so a save and a reload show the change) and the site's
//! option values. Not the token: a loaded tree takes its asset URL prefix (which holds the
//! token) per response, so every token showing the same tree, a reload's or each MCP
//! `preview_theme` call's new one, shares one entry. A few entries are kept, the least
//! recently used one dropped first: previews are one person's work at a time.
//!
//! Concurrent requests for one key share one load: the first inserts the entry and loads
//! it, the others wait on it. A load that fails is not kept, so the next request tries
//! again (and reports the same problem while the tree is unchanged).

use std::collections::VecDeque;
use std::future::Future;
use std::sync::{Arc, Mutex};

use ferropress_serve::themes::gate::Issue;
use ferropress_serve::themes::preview::PreviewTheme;
use tokio::sync::OnceCell;

/// How many loaded trees are kept.
const CAPACITY: usize = 8;

/// What a loaded tree was built from (module docs).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PreviewKey {
    pub theme: String,
    pub tree_hash: String,
    /// The site's stored theme options, serialized.
    pub values: String,
}

type Slot = Arc<OnceCell<Arc<PreviewTheme>>>;

/// The cache (module docs). Cheap to clone; clones share it.
#[derive(Clone, Default)]
pub struct ThemePreviews {
    /// Most recently used last.
    entries: Arc<Mutex<VecDeque<(PreviewKey, Slot)>>>,
}

impl ThemePreviews {
    /// The tree loaded for `key`, loading it with `load` on a miss.
    pub(crate) async fn get_or_load<F, Fut>(
        &self,
        key: PreviewKey,
        load: F,
    ) -> Result<Arc<PreviewTheme>, Issue>
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = Result<PreviewTheme, Issue>>,
    {
        let slot = self.slot(&key);
        let loaded = slot
            .get_or_try_init(|| async { load().await.map(Arc::new) })
            .await
            .cloned();
        if loaded.is_err() {
            self.forget(&key, &slot);
        }
        loaded
    }

    /// The entry for `key`, inserted (empty) if absent and moved to most recently used.
    fn slot(&self, key: &PreviewKey) -> Slot {
        let mut entries = self
            .entries
            .lock()
            .expect("the preview cache lock is never poisoned");
        let slot = match entries.iter().position(|(k, _)| k == key) {
            Some(i) => entries.remove(i).expect("the position is in range").1,
            None => Slot::default(),
        };
        entries.push_back((key.clone(), slot.clone()));
        while entries.len() > CAPACITY {
            entries.pop_front();
        }
        slot
    }

    /// Drop `key`'s entry if it is still `slot` (a failed load is not kept).
    fn forget(&self, key: &PreviewKey, slot: &Slot) {
        let mut entries = self
            .entries
            .lock()
            .expect("the preview cache lock is never poisoned");
        entries.retain(|(k, s)| !(k == key && Arc::ptr_eq(s, slot)));
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.entries.lock().unwrap().len()
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use ferropress_serve::themes::files::ThemeFiles;

    use super::*;

    fn key(n: usize) -> PreviewKey {
        PreviewKey {
            theme: "minimal".to_owned(),
            tree_hash: format!("tree-{n}"),
            values: "{}".to_owned(),
        }
    }

    fn example() -> PreviewTheme {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/themes/minimal");
        let files = ThemeFiles::read_dir(&dir).unwrap();
        PreviewTheme::load("minimal", files, &serde_json::Map::new()).unwrap()
    }

    #[tokio::test]
    async fn a_tree_loads_once_per_key_a_failure_is_not_kept_and_the_oldest_goes_first() {
        let cache = ThemePreviews::default();
        let loads = std::sync::atomic::AtomicUsize::new(0);
        let load = || async {
            loads.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Ok(example())
        };
        let first = cache.get_or_load(key(0), load).await.unwrap();
        let again = cache.get_or_load(key(0), load).await.unwrap();
        assert!(Arc::ptr_eq(&first, &again));
        assert_eq!(loads.load(std::sync::atomic::Ordering::SeqCst), 1);

        let failed = cache
            .get_or_load(key(1), || async { Err(Issue::error("compile", "broken")) })
            .await;
        assert!(failed.is_err());
        assert_eq!(cache.len(), 1, "a failed load is not kept");

        for n in 1..=CAPACITY {
            cache.get_or_load(key(n), load).await.unwrap();
        }
        assert_eq!(cache.len(), CAPACITY);
        // Key 0 was the least recently used, so it went: loading it again loads.
        let before = loads.load(std::sync::atomic::Ordering::SeqCst);
        cache.get_or_load(key(0), load).await.unwrap();
        assert_eq!(loads.load(std::sync::atomic::Ordering::SeqCst), before + 1);
    }
}
