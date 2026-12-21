//! Keyword site search: an in-memory index of the published posts and pages, kept current
//! off the change feed, that answers on every store (`docs/design/keyword-search.md`).
//!
//! Like the [`ContentIndex`](crate::ContentIndex) it is seeded from one `Post` and one `Page`
//! scan (by the regen loop's start and after a feed gap) and then updated per change from the
//! change's scalar snapshot, with no store read. Unlike it, an update changes the index in
//! place under a short write lock instead of copying it: the index holds every word of the
//! site, too much to copy per edit.
//!
//! A search reads only the index. At most [`MAX_CONCURRENT`] are ranked at once in one
//! server, each on a blocking thread; one that can't start within [`QUEUE_WAIT`] is refused
//! ([`SearchError::Busy`]), so a flood of searches can't take the server's threads from its pages.
//!
//! A results page then reads its listed entries' relations from the store
//! ([`crate::ResultLinks`]). Those reads take turns of their own
//! ([`SearchIndexHandle::read_turn`]), under the same bounds: the page is never cached, and a
//! store that reads one entry's links at a time must not be flooded by it.

use std::sync::Arc;
use std::time::Duration;

use ferropress_core::error::Result;
use ferropress_core::query::Change;
use ferropress_core::store::RhypeStore;
use ferropress_core::value::TypeName;
use ferropress_core::{PAGE_TYPE, POST_TYPE};
use parking_lot::RwLock;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

mod index;
mod rank;
#[cfg(test)]
mod tests;
mod words;

pub use index::{EntryKey, EntryKind, EntryShown, KeywordIndex};
pub use rank::{Hit, MAX_QUERY_CHARS, MAX_QUERY_WORDS, MAX_RESULTS, Query, Ranked};

/// The most searches one server ranks at once, and the most results pages it reads the store
/// for at once.
pub const MAX_CONCURRENT: usize = 4;
/// How long a search waits for its turn before it is refused.
pub const QUEUE_WAIT: Duration = Duration::from_secs(2);

/// Why a search has no answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SearchError {
    /// [`MAX_CONCURRENT`] searches were already running (or results pages reading) for
    /// [`QUEUE_WAIT`]: try again shortly.
    Busy,
    /// The ranking task failed (it panicked); the cause, for the log.
    Failed(String),
}

impl std::fmt::Display for SearchError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SearchError::Busy => f.write_str("too many searches are running; try again shortly"),
            SearchError::Failed(cause) => write!(f, "keyword search failed: {cause}"),
        }
    }
}

impl std::error::Error for SearchError {}

/// Build the index from the store: one `Post` scan and one `Page` scan, keeping the
/// published entries with a permalink.
pub async fn load_search_index(store: &Arc<dyn RhypeStore>) -> Result<KeywordIndex> {
    let mut index = KeywordIndex::default();
    for type_name in [POST_TYPE, PAGE_TYPE] {
        for obj in store.scan(&TypeName::from(type_name)).await? {
            index.add_object(type_name, &obj);
        }
    }
    Ok(index)
}

/// A cheaply cloned handle to the live [`KeywordIndex`], shared by the read path (which
/// searches it) and the regen loop (which keeps it current).
#[derive(Clone)]
pub struct SearchIndexHandle {
    index: Arc<RwLock<KeywordIndex>>,
    permits: Arc<Semaphore>,
    /// Turns to read a results page's relations, apart from `permits` so that a slow store
    /// never holds up a ranking.
    read_permits: Arc<Semaphore>,
}

impl Default for SearchIndexHandle {
    /// An empty index: every search finds nothing until the regen loop seeds it.
    fn default() -> Self {
        Self::new(KeywordIndex::default())
    }
}

impl SearchIndexHandle {
    /// A handle over `initial`.
    pub fn new(initial: KeywordIndex) -> Self {
        Self {
            index: Arc::new(RwLock::new(initial)),
            permits: Arc::new(Semaphore::new(MAX_CONCURRENT)),
            read_permits: Arc::new(Semaphore::new(MAX_CONCURRENT)),
        }
    }

    /// Replace the whole index (a reseed).
    pub fn set(&self, next: KeywordIndex) {
        *self.index.write() = next;
    }

    /// Apply one change from the feed: a published `Post` or `Page` is (re)indexed, anything
    /// else of those types taken out, other types ignored. The entry is worked out first, so
    /// the write lock is held only to swap it in, never while a long post is tokenized.
    pub fn apply_change(&self, change: &Change) {
        if let Some(prepared) = KeywordIndex::prepare_change(change) {
            self.index.write().install(prepared);
        }
    }

    /// How many entries are indexed.
    pub fn len(&self) -> usize {
        self.index.read().len()
    }

    /// Whether nothing is indexed.
    pub fn is_empty(&self) -> bool {
        self.index.read().is_empty()
    }

    /// Rank `query` now, on this thread (tests, and callers already off the async runtime).
    pub fn rank_now(&self, query: &Query) -> Ranked {
        self.index.read().rank(query)
    }

    /// Rank `query`, waiting at most [`QUEUE_WAIT`] for one of the [`MAX_CONCURRENT`] turns,
    /// on a blocking thread. A query with no words answers at once with nothing.
    pub async fn search(&self, query: &Query) -> std::result::Result<Ranked, SearchError> {
        if query.words.is_empty() {
            return Ok(Ranked::default());
        }
        let permit = turn(&self.permits).await?;
        let index = Arc::clone(&self.index);
        let query = query.clone();
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            index.read().rank(&query)
        })
        .await
        .map_err(|e| SearchError::Failed(e.to_string()))
    }

    /// A turn to read one results page's relations from the store, waiting at most
    /// [`QUEUE_WAIT`] for one of [`MAX_CONCURRENT`]. Hold it while reading.
    pub async fn read_turn(&self) -> std::result::Result<OwnedSemaphorePermit, SearchError> {
        turn(&self.read_permits).await
    }
}

/// One of `permits`, waiting at most [`QUEUE_WAIT`] for it.
async fn turn(permits: &Arc<Semaphore>) -> std::result::Result<OwnedSemaphorePermit, SearchError> {
    tokio::time::timeout(QUEUE_WAIT, Arc::clone(permits).acquire_owned())
        .await
        .map_err(|_| SearchError::Busy)?
        // The semaphore is never closed.
        .map_err(|_| SearchError::Busy)
}
