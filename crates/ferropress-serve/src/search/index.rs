//! The keyword index: an inverted index from word to the published entries that use it,
//! with what a result shows of each entry.
//!
//! It holds only PUBLISHED posts and pages with a permalink (the same gate as the content
//! index): an entry leaves on the change that unpublishes, trashes, schedules or deletes it.
//! It keeps no text, only what a result shows of each entry (its title, path, excerpt, the start
//! of its text, publish date and whether it takes comments), and per word a count of its uses
//! in the title and in the text. Words are shared (`Arc<str>`) between the
//! word table and the entries that hold them, so a common word is stored once.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use ferropress_core::comments_open::{COMMENTS_OPEN_FIELD, comments_open};
use ferropress_core::query::{Change, ChangeKind};
use ferropress_core::value::{Value, rfc3339_to_millis};
use ferropress_core::{BlockTree, Object, PAGE_TYPE, POST_TYPE, Status};

use super::words::words;
use crate::content::{EXCERPT_CHARS_DEFAULT, listing_excerpt, summary_head};
use crate::content_index::href_from_fields;

/// Whether an entry is a post or a page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum EntryKind {
    Post,
    Page,
}

impl EntryKind {
    /// The kind of `type_name`, if it is a content type the index holds.
    fn of(type_name: &str) -> Option<Self> {
        match type_name {
            POST_TYPE => Some(EntryKind::Post),
            PAGE_TYPE => Some(EntryKind::Page),
            _ => None,
        }
    }

    /// The kind as a template and MCP name it: `"post"` or `"page"`.
    pub fn as_str(self) -> &'static str {
        match self {
            EntryKind::Post => "post",
            EntryKind::Page => "page",
        }
    }
}

/// An entry's identity: a post id and a page id never collide.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct EntryKey {
    pub kind: EntryKind,
    pub id: u64,
}

/// What a result shows of an indexed entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntryShown {
    /// The title as stored (may be empty).
    pub title: String,
    /// The decoded public path: `/<slug>` for a post, `/<path>` for a page.
    pub path: String,
    /// The author's own excerpt, trimmed (may be empty).
    pub own_excerpt: String,
    /// The head of the body's prose ([`summary_head`]), which [`Self::excerpt`] cuts to a
    /// length when the author wrote no excerpt; empty when they did. Kept uncut, as a listing
    /// row bakes it, so the results page can follow the active theme's `[listing]
    /// excerpt_chars`. An entry found by a picture's alt text or caption, which the prose
    /// leaves out, shows the same.
    pub summary_head: String,
    /// The publish instant, epoch milliseconds UTC.
    pub published_at: Option<i64>,
    /// Whether the entry's own setting takes new comments
    /// ([`ferropress_core::comments_open::comments_open`]); the site's setting is applied
    /// when the page is shown.
    pub comments_open: bool,
}

impl EntryShown {
    /// The excerpt a result shows, as a listing row's: the author's own, whole, else the start
    /// of the text cut at a word to `chars` characters ([`listing_excerpt`]).
    pub fn excerpt(&self, chars: usize) -> String {
        listing_excerpt(&self.own_excerpt, &self.summary_head, chars)
    }

    /// The excerpt at the default listing length ([`EXCERPT_CHARS_DEFAULT`]), for the
    /// surfaces no theme shapes: `/api/search` and MCP's `search_content`.
    pub fn default_excerpt(&self) -> String {
        self.excerpt(EXCERPT_CHARS_DEFAULT)
    }
}

/// One indexed entry.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Entry {
    pub(super) shown: EntryShown,
    /// How many words its text has, for length normalization.
    pub(super) text_words: u32,
    /// Its distinct words, so the entry can be taken out of each word's list.
    words: Box<[Arc<str>]>,
}

/// How often one word appears in one entry. Saturates (a count past `u16::MAX` ranks the
/// same as one at it).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Uses {
    pub(super) title: u16,
    pub(super) text: u16,
}

/// The index. See the module docs.
#[derive(Debug, Default)]
pub struct KeywordIndex {
    /// Word → the entries using it, ordered so a prefix's words are one range.
    pub(super) words: BTreeMap<Arc<str>, HashMap<EntryKey, Uses>>,
    pub(super) entries: HashMap<EntryKey, Entry>,
    /// The sum of every entry's `text_words`, for the average text length.
    pub(super) total_text_words: u64,
}

/// A change to one entry, worked out with no lock held (tokenizing a long post is the slow
/// part), then applied under the write lock by [`KeywordIndex::install`].
#[derive(Debug)]
pub(crate) struct Prepared {
    key: EntryKey,
    /// The entry to index, or `None` to take it out (unpublished, no permalink, deleted).
    entry: Option<PreparedEntry>,
}

/// A published entry, ready to index.
#[derive(Debug)]
struct PreparedEntry {
    shown: EntryShown,
    text_words: u32,
    uses: BTreeMap<String, Uses>,
}

/// The fields of a content object the index reads, from a scanned object or a change's
/// snapshot alike.
pub(super) struct Fields<'a> {
    pub(super) string: &'a dyn Fn(&str) -> Option<String>,
    /// The body, as stored.
    pub(super) block_tree: Option<&'a serde_json::Value>,
    pub(super) published_at: Option<i64>,
    /// The entry's own comments setting, read as [`comments_open`] reads it.
    pub(super) comments_open: bool,
}

impl KeywordIndex {
    /// How many entries are indexed.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether nothing is indexed.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Index `obj` (a scanned `Post` or `Page`), or leave it out when it isn't published.
    pub(crate) fn add_object(&mut self, type_name: &str, obj: &Object) {
        let Some(kind) = EntryKind::of(type_name) else {
            return;
        };
        let string = |field: &str| match obj.get(field) {
            Some(Value::String(s)) => Some(s.clone()),
            _ => None,
        };
        let fields = Fields {
            string: &string,
            block_tree: match obj.get("block_tree") {
                Some(Value::Json(json)) => Some(json),
                _ => None,
            },
            published_at: obj.get("published_at").and_then(Value::as_datetime),
            comments_open: comments_open(obj),
        };
        let key = EntryKey { kind, id: obj.id.0 };
        self.install(Prepared {
            key,
            entry: prepare(type_name, &fields),
        });
    }

    /// What one `Post`/`Page` change does to the index, read off its full scalar snapshot
    /// with no store read and without the index: a published entry is (re)indexed, anything
    /// else taken out. `None` for a type the index ignores.
    pub(crate) fn prepare_change(change: &Change) -> Option<Prepared> {
        let type_name = change.type_name.as_str();
        let kind = EntryKind::of(type_name)?;
        let key = EntryKey {
            kind,
            id: change.object_id.0,
        };
        let snapshot = match (&change.kind, change.fields.as_ref()) {
            (ChangeKind::Delete, _) | (_, None) => return Some(Prepared { key, entry: None }),
            (_, Some(fields)) => fields,
        };
        let string = |field: &str| {
            snapshot
                .get(field)
                .and_then(|v| v.as_str())
                .map(str::to_owned)
        };
        let published_at = match snapshot.get("published_at") {
            Some(serde_json::Value::String(s)) => rfc3339_to_millis(s),
            Some(other) => other.as_i64(),
            None => None,
        };
        // As `comments_open` reads a stored object: only an explicit `false` closes them.
        let comments_open = !matches!(
            snapshot.get(COMMENTS_OPEN_FIELD),
            Some(serde_json::Value::Bool(false))
        );
        let fields = Fields {
            string: &string,
            block_tree: snapshot.get("block_tree").filter(|v| !v.is_null()),
            published_at,
            comments_open,
        };
        Some(Prepared {
            key,
            entry: prepare(type_name, &fields),
        })
    }

    /// Set the prepared entry: take out what `key` held, then index the new entry, if any.
    pub(crate) fn install(&mut self, prepared: Prepared) {
        let Prepared { key, entry } = prepared;
        self.remove(key);
        let Some(PreparedEntry {
            shown,
            text_words,
            uses,
        }) = entry
        else {
            return;
        };
        let mut held = Vec::with_capacity(uses.len());
        for (word, u) in uses {
            let shared = match self.words.get_key_value(word.as_str()) {
                Some((shared, _)) => Arc::clone(shared),
                None => Arc::from(word),
            };
            self.words
                .entry(Arc::clone(&shared))
                .or_default()
                .insert(key, u);
            held.push(shared);
        }
        self.total_text_words += u64::from(text_words);
        self.entries.insert(
            key,
            Entry {
                shown,
                text_words,
                words: held.into_boxed_slice(),
            },
        );
    }

    /// Take `key` out of the index, and every word only it used.
    fn remove(&mut self, key: EntryKey) {
        let Some(entry) = self.entries.remove(&key) else {
            return;
        };
        self.total_text_words -= u64::from(entry.text_words);
        for word in entry.words.iter() {
            if let Some(list) = self.words.get_mut(word) {
                list.remove(&key);
                if list.is_empty() {
                    self.words.remove(word);
                }
            }
        }
    }

    /// The entry shown for `key`, if indexed.
    pub fn shown(&self, key: EntryKey) -> Option<&EntryShown> {
        self.entries.get(&key).map(|entry| &entry.shown)
    }
}

/// The entry `fields` index as: `None` unless published with a permalink.
fn prepare(type_name: &str, fields: &Fields<'_>) -> Option<PreparedEntry> {
    if (fields.string)("status").as_deref() != Some(Status::Published.as_str()) {
        return None;
    }
    let path = href_from_fields(type_name, |f| (fields.string)(f))?;
    let title = (fields.string)("title").unwrap_or_default();
    let text = (fields.string)("plaintext").unwrap_or_default();
    let excerpt = (fields.string)("excerpt").unwrap_or_default();
    let own_excerpt = excerpt.trim().to_owned();
    let summary_head = match fields.block_tree {
        Some(json) if own_excerpt.is_empty() => body_head(json, &path),
        _ => String::new(),
    };
    let mut uses: BTreeMap<String, Uses> = BTreeMap::new();
    for word in words(&title) {
        let u = uses.entry(word).or_default();
        u.title = u.title.saturating_add(1);
    }
    let text_words = words(&text);
    let text_len = u32::try_from(text_words.len()).unwrap_or(u32::MAX);
    for word in text_words {
        let u = uses.entry(word).or_default();
        u.text = u.text.saturating_add(1);
    }
    Some(PreparedEntry {
        shown: EntryShown {
            title,
            path,
            own_excerpt,
            summary_head,
            published_at: fields.published_at,
            comments_open: fields.comments_open,
        },
        text_words: text_len,
        uses,
    })
}

/// The [`summary_head`] of a stored body. One that doesn't parse has none (logged), as in a
/// listing row: the entry is still found, by its title and text.
fn body_head(block_tree: &serde_json::Value, path: &str) -> String {
    match BlockTree::from_json_value(block_tree.clone()) {
        Ok(tree) => summary_head(&tree),
        Err(e) => {
            tracing::warn!(
                error = %e, path,
                "could not parse a searchable entry's block tree; its results show no excerpt",
            );
            String::new()
        }
    }
}
