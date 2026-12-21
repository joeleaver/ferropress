//! How many approved comments each post and page has: the `comment_count` templates read on
//! `single.html` and on every listing row (`posts[].comment_count`).
//!
//! **Composed live, never baked.** A count changes with every moderation decision, and a
//! busy thread makes many of them. Baking the number into the cached page would mean
//! rebuilding the post's page and every listing that shows it on each approve, unapprove,
//! spam, trash or delete. So, like the byline names ([`crate::authors`]) and the older/newer
//! links ([`crate::content_index`]), the counts live in memory and the read path reads them
//! from a snapshot on every request. A moderation decision changes one number here and
//! evicts nothing: the post's cached page and the listings around it stay byte-for-byte as
//! they were, and the next request composes the new count over them.
//!
//! **Kept current off the change feed.** [`load_comment_counts`] seeds the counts at boot
//! (and again after a feed gap, [`crate::resync`]): one `Comment` scan and one batched link
//! read per relation. Thereafter the regen loop hands every `Comment` change to
//! [`CommentCountsHandle::apply_comment_change`]. A change carries the comment's scalars
//! (so its `status`) but not its relations, and a delete carries no link at all, so the
//! handle remembers, for every comment it has seen, which entry it is on and whether it is
//! approved. A comment's entry is read from the store once, the first time the comment is
//! seen; a comment never moves to another entry (the admin's edit keeps its place), so later
//! changes need no store read. Deleting a post or page forgets its comments and its count
//! ([`CommentCountsHandle::forget_entry`]), whether or not the store reports the cascaded
//! comment deletes.
//!
//! **What counts.** Approved comments only, replies included, as WordPress's
//! `comment_count` does. Pending, spam and trashed comments count nothing.
//!
//! The regen loop is the only writer. Reads clone the snapshot `Arc` under a short read
//! lock, so a render never sees a half-applied change.

use std::collections::HashMap;
use std::sync::Arc;

use ferropress_core::error::{CoreError, Result};
use ferropress_core::query::{Change, ChangeKind};
use ferropress_core::store::RhypeStore;
use ferropress_core::value::{ObjectId, TypeName, Value};
use ferropress_core::{COMMENT_TYPE, CommentStatus, PAGE_TYPE, POST_TYPE};
use parking_lot::{Mutex, RwLock};

/// How many comments to resolve per batched link read while seeding.
const SEED_BATCH: usize = 500;

/// The entry a comment is on: a `Post` or a `Page`, kept apart so a post and a page with the
/// same id never share a count (nor a comments feed, [`crate::feed`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Entry {
    Post(u64),
    Page(u64),
}

impl Entry {
    /// The entry `type_name` (a [`POST_TYPE`] or [`PAGE_TYPE`]) object `id` is.
    pub(crate) fn of(type_name: &str, id: u64) -> Option<Self> {
        match type_name {
            POST_TYPE => Some(Self::Post(id)),
            PAGE_TYPE => Some(Self::Page(id)),
            _ => None,
        }
    }
}

/// The approved-comment count of every post and page that has any. An entry with none is
/// absent and reads as zero.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CommentCounts {
    counts: HashMap<Entry, u32>,
}

impl CommentCounts {
    /// How many approved comments post `id` has.
    pub fn post(&self, id: u64) -> u32 {
        self.get(Entry::Post(id))
    }

    /// How many approved comments page `id` has.
    pub fn page(&self, id: u64) -> u32 {
        self.get(Entry::Page(id))
    }

    /// How many approved comments the post (`is_post`) or page `id` has.
    pub fn of(&self, is_post: bool, id: u64) -> u32 {
        if is_post {
            self.post(id)
        } else {
            self.page(id)
        }
    }

    fn get(&self, entry: Entry) -> u32 {
        self.counts.get(&entry).copied().unwrap_or(0)
    }

    fn add(&mut self, entry: Entry) {
        *self.counts.entry(entry).or_default() += 1;
    }

    fn remove(&mut self, entry: Entry) {
        if let Some(n) = self.counts.get_mut(&entry) {
            *n = n.saturating_sub(1);
            if *n == 0 {
                self.counts.remove(&entry);
            }
        }
    }
}

/// What the handle remembers of one comment: where it is and whether it counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Seen {
    entry: Entry,
    approved: bool,
}

/// Every comment the counts were built from, with the counts themselves: what
/// [`load_comment_counts`] reads and [`CommentCountsHandle::set`] installs.
#[derive(Debug, Clone, Default)]
pub struct CommentLedger {
    seen: HashMap<u64, Seen>,
    counts: CommentCounts,
}

impl CommentLedger {
    /// The counts this ledger holds.
    pub fn counts(&self) -> &CommentCounts {
        &self.counts
    }

    /// Record comment `id` on `entry`, replacing what was known of it. Whether anything
    /// changed in the counts.
    fn record(&mut self, id: u64, next: Option<Seen>) -> bool {
        let before = match next {
            Some(seen) => self.seen.insert(id, seen),
            None => self.seen.remove(&id),
        };
        let counted = |s: Option<Seen>| s.filter(|s| s.approved).map(|s| s.entry);
        let (was, now) = (counted(before), counted(next));
        if was == now {
            return false;
        }
        if let Some(entry) = was {
            self.counts.remove(entry);
        }
        if let Some(entry) = now {
            self.counts.add(entry);
        }
        true
    }
}

/// Whether a comment's `status` scalar (off a change snapshot) is approved.
fn approved_in(fields: &serde_json::Value) -> bool {
    fields.get("status").and_then(serde_json::Value::as_str)
        == Some(CommentStatus::Approved.as_str())
}

/// Read every comment's entry and status from the store: the boot seed, and the rebuild
/// after a feed gap.
pub async fn load_comment_counts(store: &Arc<dyn RhypeStore>) -> Result<CommentLedger> {
    let comment_type = TypeName::from(COMMENT_TYPE);
    let comments = store.scan(&comment_type).await?;
    let mut ledger = CommentLedger::default();
    for batch in comments.chunks(SEED_BATCH) {
        let ids: Vec<ObjectId> = batch.iter().map(|c| c.id).collect();
        let posts = store.get_links_many(&comment_type, &ids, "post").await?;
        let pages = store.get_links_many(&comment_type, &ids, "page").await?;
        for ((comment, post), page) in batch.iter().zip(posts).zip(pages) {
            let Some(entry) = entry_of(&post, &page) else {
                continue;
            };
            let approved = matches!(
                comment.get("status"),
                Some(Value::String(s)) if s == CommentStatus::Approved.as_str()
            );
            ledger.record(comment.id.0, Some(Seen { entry, approved }));
        }
    }
    Ok(ledger)
}

/// The entry a comment's `post` / `page` links name. A comment is on exactly one; a post
/// link wins should both ever be set, as the rest of the read path resolves them
/// ([`crate::recent_comments`]).
fn entry_of(post: &[ObjectId], page: &[ObjectId]) -> Option<Entry> {
    match (post.first(), page.first()) {
        (Some(id), _) => Some(Entry::Post(id.0)),
        (None, Some(id)) => Some(Entry::Page(id.0)),
        (None, None) => None,
    }
}

/// The entry comment `id` is on, read from the store; `None` when the comment is gone (a
/// delete committed after the change being applied) or is on nothing.
pub(crate) async fn read_entry(store: &Arc<dyn RhypeStore>, id: ObjectId) -> Result<Option<Entry>> {
    let comment_type = TypeName::from(COMMENT_TYPE);
    let links = |field: &'static str| {
        let comment_type = comment_type.clone();
        async move {
            match store.get_links_many(&comment_type, &[id], field).await {
                Ok(mut rows) => Ok(rows.pop().unwrap_or_default()),
                Err(CoreError::NotFound { .. }) => Ok(Vec::new()),
                Err(e) => Err(e),
            }
        }
    };
    let post = links("post").await?;
    let page = links("page").await?;
    Ok(entry_of(&post, &page))
}

/// A cheaply cloneable handle to the live counts, shared by the read path (which composes
/// `comment_count`) and the regen loop (which keeps them current).
#[derive(Clone, Default)]
pub struct CommentCountsHandle(Arc<Inner>);

#[derive(Default)]
struct Inner {
    /// What renders read.
    current: RwLock<Arc<CommentCounts>>,
    /// What the writer keeps: every comment seen, and the counts `current` was cut from.
    ledger: Mutex<CommentLedger>,
}

impl CommentCountsHandle {
    /// A handle holding `ledger`'s counts.
    pub fn new(ledger: CommentLedger) -> Self {
        let handle = Self::default();
        handle.set(ledger);
        handle
    }

    /// The current counts. Cloning the `Arc` is cheap; hold it for one render.
    pub fn current(&self) -> Arc<CommentCounts> {
        Arc::clone(&self.0.current.read())
    }

    /// Replace everything known (a full reseed).
    pub fn set(&self, ledger: CommentLedger) {
        let mut held = self.0.ledger.lock();
        *self.0.current.write() = Arc::new(ledger.counts.clone());
        *held = ledger;
    }

    /// Apply one `Comment` change from the feed, answering the entry the comment is on (for a
    /// delete, the entry it was on), or `None` when that is not known: a comment on nothing,
    /// or the delete of one never seen. A change that moves no count (a new pending comment,
    /// an edit of an approved one, spam moved to the trash) publishes nothing.
    pub(crate) async fn apply_comment_change(
        &self,
        store: &Arc<dyn RhypeStore>,
        change: &Change,
    ) -> Result<Option<Entry>> {
        if change.type_name.as_str() != COMMENT_TYPE {
            return Ok(None);
        }
        let id = change.object_id.0;
        let (entry, next) = match change.kind {
            ChangeKind::Delete => (self.0.ledger.lock().seen.get(&id).map(|s| s.entry), None),
            ChangeKind::Create | ChangeKind::Update => {
                let approved = change.fields.as_ref().is_some_and(approved_in);
                let known = self.0.ledger.lock().seen.get(&id).map(|s| s.entry);
                let entry = match known {
                    Some(entry) => Some(entry),
                    None => read_entry(store, change.object_id).await?,
                };
                // On nothing (deleted since, or never attached): its delete, if any,
                // finds nothing to undo.
                let Some(entry) = entry else { return Ok(None) };
                (Some(entry), Some(Seen { entry, approved }))
            }
        };
        let mut ledger = self.0.ledger.lock();
        if ledger.record(id, next) {
            *self.0.current.write() = Arc::new(ledger.counts.clone());
        }
        Ok(entry)
    }

    /// Forget every comment on the post or page a `Post`/`Page` delete removed, and its
    /// count. The store deletes an entry's comments with it; this does not depend on how,
    /// or whether, those deletes reach the feed.
    pub fn forget_entry(&self, change: &Change) {
        if !matches!(change.kind, ChangeKind::Delete) {
            return;
        }
        let entry = match change.type_name.as_str() {
            POST_TYPE => Entry::Post(change.object_id.0),
            PAGE_TYPE => Entry::Page(change.object_id.0),
            _ => return,
        };
        let mut ledger = self.0.ledger.lock();
        let before = ledger.seen.len();
        ledger.seen.retain(|_, seen| seen.entry != entry);
        let had_count = ledger.counts.counts.remove(&entry).is_some();
        if had_count || ledger.seen.len() != before {
            *self.0.current.write() = Arc::new(ledger.counts.clone());
        }
    }
}

#[cfg(test)]
#[path = "comment_counts_tests.rs"]
mod tests;
